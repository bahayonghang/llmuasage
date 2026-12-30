pub(crate) mod csv;
pub(crate) mod initial_size;
pub(crate) mod source_picker;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::mem::size_of_val;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use async_channel::Sender;
use gpui::{Window, WindowBackgroundAppearance};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tokio::sync::watch;
use windows::Foundation::TypedEventHandler;
use windows::UI::ViewManagement::UISettings;
use windows::Wdk::System::SystemServices::RtlGetVersion;
use windows::Win32::Foundation::{
    HANDLE, HWND, LPARAM, LRESULT, WAIT_ABANDONED, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DWM_SYSTEMBACKDROP_TYPE, DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE, DwmGetWindowAttribute, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    COLOR_HIGHLIGHT, COLOR_HIGHLIGHTTEXT, COLOR_WINDOW, COLOR_WINDOWTEXT, GetSysColor,
};
use windows::Win32::System::SystemInformation::OSVERSIONINFOEXW;
use windows::Win32::System::SystemServices::VER_NT_WORKSTATION;
use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
use windows::Win32::System::WindowsProgramming::QueryInterruptTimePrecise;
use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetPropW, GetSystemMenu, HTCAPTION, IsIconic,
    IsWindowVisible, PBT_APMRESUMEAUTOMATIC, PBT_APMSUSPEND, PostMessageW, RemovePropW,
    SMTO_ABORTIFHUNG, SMTO_BLOCK, SPI_GETHIGHCONTRAST, SW_RESTORE, SW_SHOWNOACTIVATE,
    SendMessageTimeoutW, SetForegroundWindow, SetPropW, ShowWindow, ShowWindowAsync,
    SystemParametersInfoW, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_ACTIVATE, WM_APP,
    WM_DWMCOMPOSITIONCHANGED, WM_NCDESTROY, WM_NCRBUTTONDOWN, WM_NCRBUTTONUP, WM_POWERBROADCAST,
    WM_SETTINGCHANGE, WM_SYSCOLORCHANGE, WM_SYSCOMMAND, WM_THEMECHANGED,
};
use windows::core::{BOOL, HSTRING, IInspectable, Owned, PCWSTR};

// Serialize discovery through publication of the real GPUI HWND. A second
// launch can arrive while the first one is still initializing the renderer.
pub struct Instance {
    name: HSTRING,
    foreground_at_launch: HWND,
    startup: Cell<Option<Owned<HANDLE>>>,
}

fn profile_name(profile: &Path) -> Result<HSTRING> {
    // The directory need not exist. Windows absolute paths resolve "." and
    // ".." without accessing the profile or creating a lock file in it.
    let path = std::path::absolute(profile)?;
    let mut hash = DefaultHasher::new();
    if let Some(path) = path.to_str() {
        Path::new(&path.to_lowercase()).hash(&mut hash);
    } else {
        path.hash(&mut hash);
    }
    Ok(format!(r"Local\llmusage.gpui.{:016x}", hash.finish()).into())
}

impl Instance {
    pub fn claim(profile: &Path) -> Result<Option<Self>> {
        Self::claim_with_timeout(profile, 15_000)
    }

    fn claim_with_timeout(profile: &Path, timeout_ms: u32) -> Result<Option<Self>> {
        // Both the startup lock and the first frame can outlive a window switch.
        let foreground_at_launch = unsafe { GetForegroundWindow() };
        let name = profile_name(profile)?;
        let mutex = unsafe { Owned::new(CreateMutexW(None, false, &name)?) };
        ensure!(
            matches!(
                unsafe { WaitForSingleObject(*mutex, timeout_ms) },
                WAIT_OBJECT_0 | WAIT_ABANDONED
            ),
            "Could not acquire the desktop startup lock"
        );
        let instance = Self {
            name,
            foreground_at_launch,
            startup: Cell::new(Some(mutex)),
        };
        if let Some(hwnd) = existing_window(&instance.name)? {
            activate(hwnd, foreground_at_launch)?;
            return Ok(None);
        }
        Ok(Some(instance))
    }

    pub fn attach(&self, window: &Window) -> Result<()> {
        let hwnd = native_handle(window).context("GPUI did not provide a Win32 window")?;
        let (changed, changes) = async_channel::bounded(1);
        let state = Rc::new(WindowState {
            name: self.name.clone(),
            version: os_version(),
            effects: Effects::observe(changed.clone()),
            changed,
            request: Cell::new(None),
            appearance: Cell::new(Appearance::default()),
            csv: Cell::new(None),
            picker: Cell::new(None),
        });
        unsafe {
            ensure!(
                SetWindowSubclass(hwnd, Some(window_proc), 1, 0).as_bool(),
                "Cannot observe desktop window messages"
            );
            if let Err(error) = SetPropW(hwnd, &self.name, Some(hwnd.into())) {
                let _ = RemoveWindowSubclass(hwnd, Some(window_proc), 1);
                return Err(error.into());
            }
        }
        WINDOWS.with_borrow_mut(|windows| windows.insert(hwnd.0, state));

        // AccessKit must be attached before the first WM_ACTIVATE.
        let foreground_at_launch = self.foreground_at_launch;
        window.on_next_frame(move |window, cx| {
            request_foreground(hwnd, foreground_at_launch);
            // Refresh after GPUI has finished applying the system caption colour.
            window
                .spawn(cx, async move |cx| {
                    while changes.recv().await.is_ok() {
                        let Some(state) = window_state(hwnd) else {
                            break;
                        };
                        state.request.set(None);
                        if cx.update(|window, _| window.refresh()).is_err() {
                            break;
                        }
                    }
                })
                .detach();
        });
        self.release()
    }

    fn release(&self) -> Result<()> {
        if let Some(mutex) = self.startup.take() {
            unsafe { ReleaseMutex(*mutex)? };
        }
        Ok(())
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        let _ = self.release();
    }
}

fn native_handle(window: &Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(HWND(handle.hwnd.get() as *mut _)),
        _ => None,
    }
}

/// GPUI 0.3 on Windows implements zoom() as SW_MAXIMIZE even when
/// already maximized. Keyboard and UIA actions need the other direction.
pub fn toggle_maximize(window: &Window) {
    if window.is_maximized() {
        if let Some(hwnd) = native_handle(window) {
            let _ = unsafe { ShowWindowAsync(hwnd, SW_RESTORE) };
        }
    } else {
        window.zoom_window();
    }
}

fn existing_window(name: &HSTRING) -> Result<Option<HWND>> {
    struct Search {
        name: PCWSTR,
        found: Option<HWND>,
    }

    unsafe extern "system" fn visit(hwnd: HWND, param: LPARAM) -> BOOL {
        // EnumWindows invokes this synchronously while Search and name live.
        let search = unsafe { &mut *(param.0 as *mut Search) };
        if unsafe { GetPropW(hwnd, search.name) } == HANDLE::from(hwnd) {
            search.found = Some(hwnd);
        }
        true.into()
    }

    let mut search = Search {
        name: PCWSTR(name.as_ptr()),
        found: None,
    };
    unsafe { EnumWindows(Some(visit), LPARAM((&raw mut search) as isize))? };
    Ok(search.found)
}

const WAKE: u32 = WM_APP + 1;
const SAVE_CSV: u32 = WM_APP + 2;
const PICK_SOURCE: u32 = WM_APP + 3;

fn request_foreground(hwnd: HWND, foreground_at_launch: HWND) {
    // Only the launching process asks, once. Windows may decline the request.
    if hwnd != foreground_at_launch && unsafe { GetForegroundWindow() } == foreground_at_launch {
        let _ = unsafe { SetForegroundWindow(hwnd) };
    }
}

fn activate(hwnd: HWND, foreground_at_launch: HWND) -> Result<()> {
    // Restore on the owning UI thread first, then request foreground from the
    // user-launched process. Never change the system foreground-lock policy.
    let mut restored = 0;
    let delivered = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WAKE,
            WPARAM(foreground_at_launch.0 as usize),
            LPARAM(0),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            5_000,
            Some(&mut restored),
        )
    };
    ensure!(
        delivered.0 != 0 && restored != 0,
        "The existing desktop window did not respond"
    );
    request_foreground(hwnd, foreground_at_launch);
    unsafe {
        ensure!(
            IsWindowVisible(hwnd).as_bool() && !IsIconic(hwnd).as_bool(),
            "The existing desktop window was not restored"
        );
    }
    Ok(())
}

// Window callbacks and GPUI render on the same thread. Never borrow this map
// across a Win32 call: showing a window can synchronously dispatch messages.
thread_local! {
    static WINDOWS: RefCell<HashMap<*mut std::ffi::c_void, Rc<WindowState>>> = RefCell::default();
    static RESUMED: watch::Sender<Resume> = watch::Sender::new(Resume::default());
}

pub(crate) fn uptime() -> Duration {
    Duration::from_nanos(unsafe { QueryInterruptTimePrecise() } * 100)
}

#[derive(Default)]
pub(crate) struct Resume {
    due: Duration,
    suspended: Option<Duration>,
    crossed: Option<bool>,
}

impl Resume {
    pub(crate) fn crossed_deadline(&self) -> Option<bool> {
        // 到期计时器可能早于恢复消息。此时仍能根据挂起时间判断本次休眠。
        if self.crossed == Some(true) {
            return Some(true);
        }
        self.suspended
            .map(|start| start <= self.due)
            .or(self.crossed)
    }
}

// 重排时即使截止时间相同也要清除上轮结果。尚未恢复的挂起要保留，按新截止时间配对判断。
pub(crate) fn resume_events(due: Duration) -> watch::Receiver<Resume> {
    RESUMED.with(|events| {
        events.send_modify(|state| {
            state.due = due;
            state.crossed = None;
        });
        events.subscribe()
    })
}

fn suspend(now: Duration) {
    RESUMED.with(|events| {
        events.send_if_modified(|state| {
            state.suspended.get_or_insert(now);
            false // 只记第一次挂起，不唤醒计时任务。
        });
    });
}

fn resume(now: Duration) {
    RESUMED.with(|events| {
        events.send_if_modified(|state| {
            let Some(start) = state.suspended.take() else {
                return false;
            };
            // watch 会合并通知，必须在消息到达时累积本轮是否睡过截止。
            *state.crossed.get_or_insert(false) |= start <= state.due && state.due <= now;
            true
        });
    });
}

#[cfg(test)]
pub(crate) fn simulate_sleep(start: Duration, end: Duration) {
    suspend(start);
    resume(end);
}

struct WindowState {
    name: HSTRING,
    version: Option<OSVERSIONINFOEXW>,
    effects: Option<Effects>,
    changed: Sender<()>,
    request: Cell<Option<(bool, bool)>>,
    appearance: Cell<Appearance>,
    csv: Cell<Option<csv::Response>>,
    picker: Cell<Option<source_picker::Request>>,
}

fn window_state(hwnd: HWND) -> Option<Rc<WindowState>> {
    WINDOWS.with_borrow(|windows| windows.get(&hwnd.0).cloned())
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    match message {
        // With an extended client area DefWindowProc may re-test the
        // pointer against the absent OS caption and discard WM_CONTEXTMENU.
        // Own just the caption gesture and let Windows supply the menu.
        WM_NCRBUTTONDOWN if wparam.0 == HTCAPTION as usize => return LRESULT(0),
        WM_NCRBUTTONUP if wparam.0 == HTCAPTION as usize => unsafe {
            let menu = GetSystemMenu(hwnd, false);
            if !menu.0.is_null() {
                let x = i32::from(lparam.0 as i16);
                let y = i32::from((lparam.0 >> 16) as i16);
                // TPM_RETURNCMD returns a command id through BOOL, or zero
                // on cancel. Send exactly one native command after dismissal.
                let id = TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_RIGHTBUTTON,
                    x,
                    y,
                    None,
                    hwnd,
                    None,
                );
                if id.0 != 0 {
                    let _ = PostMessageW(Some(hwnd), WM_SYSCOMMAND, WPARAM(id.0 as usize), lparam);
                }
                return LRESULT(0);
            }
        },
        PICK_SOURCE => {
            if let Some(request) = window_state(hwnd).and_then(|state| state.picker.take()) {
                request.run(hwnd);
            }
            return LRESULT(0);
        }
        SAVE_CSV => {
            if let Some(send) = window_state(hwnd).and_then(|state| state.csv.take())
                && !send.is_closed()
            {
                let _ = send.try_send(csv::dialog(hwnd));
            }
            return LRESULT(0);
        }
        WAKE => unsafe {
            // SW_RESTORE can itself activate the window. A delayed wake must
            // still restore it, but never displace a newer foreground window.
            if IsIconic(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
                let show = if GetForegroundWindow().0 as usize == wparam.0 {
                    SW_RESTORE
                } else {
                    SW_SHOWNOACTIVATE
                };
                let _ = ShowWindow(hwnd, show);
            }
            return LRESULT(1);
        },
        WM_POWERBROADCAST if wparam.0 == PBT_APMSUSPEND as usize => suspend(uptime()),
        WM_POWERBROADCAST if wparam.0 == PBT_APMRESUMEAUTOMATIC as usize => resume(uptime()),
        WM_NCDESTROY => {
            let _ = unsafe { RemoveWindowSubclass(hwnd, Some(window_proc), id) };
            if let Some(state) = WINDOWS.with_borrow_mut(|windows| windows.remove(&hwnd.0)) {
                let _ = unsafe { RemovePropW(hwnd, &state.name) };
            }
        }
        _ => {}
    }
    let result = unsafe { DefSubclassProc(hwnd, message, wparam, lparam) };
    if matches!(
        message,
        WM_ACTIVATE
            | WM_SETTINGCHANGE
            | WM_THEMECHANGED
            | WM_SYSCOLORCHANGE
            | WM_DWMCOMPOSITIONCHANGED
    ) && let Some(state) = window_state(hwnd)
    {
        let _ = state.changed.try_send(());
    }
    result
}

struct Effects {
    settings: UISettings,
    token: i64,
}

impl Effects {
    fn observe(changed: Sender<()>) -> Option<Self> {
        let settings = UISettings::new().ok()?;
        let handler = TypedEventHandler::<UISettings, IInspectable>::new(move |_, _| {
            let _ = changed.try_send(());
            Ok(())
        });
        let token = settings.AdvancedEffectsEnabledChanged(&handler).ok()?;
        Some(Self { settings, token })
    }
}

impl Drop for Effects {
    fn drop(&mut self) {
        let _ = self
            .settings
            .RemoveAdvancedEffectsEnabledChanged(self.token);
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Appearance {
    pub mica: bool,
    pub fallback: Fallback,
    pub contrast: Option<Contrast>,
}

#[derive(Clone, Copy, Debug, Default)]
pub enum Fallback {
    #[default]
    Unavailable,
    Unsupported,
    Disabled,
    HighContrast,
    Solid,
    Dwm,
}

#[derive(Clone, Copy, Debug)]
pub struct Contrast {
    pub background: u32,
    pub text: u32,
    pub highlight: u32,
    pub selected_text: u32,
}

impl Appearance {
    fn resolve(
        high_contrast: Option<bool>,
        colors: impl FnOnce() -> Contrast,
        enable_mica: impl FnOnce() -> bool,
    ) -> Self {
        Self {
            mica: high_contrast == Some(false) && enable_mica(),
            fallback: if high_contrast == Some(true) {
                Fallback::HighContrast
            } else {
                Fallback::Unavailable
            },
            contrast: (high_contrast == Some(true)).then(colors),
        }
    }
}

impl Contrast {
    fn from_colorrefs(background: u32, text: u32, highlight: u32, selected_text: u32) -> Self {
        // COLORREF packs 0x00BBGGRR, GPUI takes 0xRRGGBB.
        let rgb = |color: u32| color.swap_bytes() >> 8;
        Self {
            background: rgb(background),
            text: rgb(text),
            highlight: rgb(highlight),
            selected_text: rgb(selected_text),
        }
    }
}

fn try_mica(
    os: Option<&OSVERSIONINFOEXW>,
    effects: impl FnOnce() -> Option<bool>,
    apply: impl FnOnce() -> Option<DWM_SYSTEMBACKDROP_TYPE>,
) -> bool {
    os.is_some_and(|v| {
        v.dwMajorVersion == 10
            && v.dwMinorVersion == 0
            && u32::from(v.wProductType) == VER_NT_WORKSTATION
            && v.dwBuildNumber >= 22621
    }) && effects() == Some(true)
        && apply() == Some(DWMSBT_MAINWINDOW)
}

fn os_version() -> Option<OSVERSIONINFOEXW> {
    let mut version = OSVERSIONINFOEXW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOEXW>() as u32,
        ..Default::default()
    };
    // RtlGetVersion accepts the extended record when its full size is passed.
    unsafe { RtlGetVersion((&raw mut version).cast()) }
        .is_ok()
        .then_some(version)
}

fn high_contrast() -> Option<bool> {
    let mut info = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            info.cbSize,
            Some((&raw mut info).cast()),
            Default::default(),
        )
    }
    .ok()?;
    Some(info.dwFlags.contains(HCF_HIGHCONTRASTON))
}

fn system_colors() -> Contrast {
    unsafe {
        Contrast::from_colorrefs(
            GetSysColor(COLOR_WINDOW),
            GetSysColor(COLOR_WINDOWTEXT),
            GetSysColor(COLOR_HIGHLIGHT),
            GetSysColor(COLOR_HIGHLIGHTTEXT),
        )
    }
}

fn backdrop(hwnd: HWND) -> Option<DWM_SYSTEMBACKDROP_TYPE> {
    let mut value = DWMSBT_NONE;
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            (&raw mut value).cast(),
            size_of_val(&value) as u32,
        )
    }
    .ok()?;
    Some(value)
}

pub fn appearance(window: &mut Window, light: bool, solid: bool) -> Appearance {
    let Some((hwnd, state)) = native_handle(window).and_then(|h| window_state(h).map(|s| (h, s)))
    else {
        return Appearance::resolve(high_contrast(), system_colors, || false);
    };
    let previous = state.appearance.get();
    if state.request.get() == Some((light, solid)) {
        return previous;
    }

    let contrast = high_contrast();
    let dark = BOOL::from(!light && contrast == Some(false));
    let caption = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark).cast(),
            size_of_val(&dark) as u32,
        )
    };
    let mut requested = previous.mica;
    let mut fallback = if solid {
        Fallback::Solid
    } else if caption.is_err() {
        Fallback::Dwm
    } else {
        Fallback::Unsupported
    };
    let mut resolved = Appearance::resolve(contrast, system_colors, || {
        !solid
            && caption.is_ok()
            && try_mica(
                state.version.as_ref(),
                || {
                    let enabled = state
                        .effects
                        .as_ref()
                        .and_then(|e| e.settings.AdvancedEffectsEnabled().ok());
                    fallback = match enabled {
                        Some(true) => Fallback::Dwm,
                        Some(false) => Fallback::Disabled,
                        None => Fallback::Unavailable,
                    };
                    enabled
                },
                || {
                    if !previous.mica {
                        requested = true;
                        window.set_background_appearance(WindowBackgroundAppearance::MicaBackdrop);
                    }
                    backdrop(hwnd)
                },
            )
    });
    if contrast == Some(false) {
        resolved.fallback = fallback;
    }
    if requested && !resolved.mica {
        // GPUI's Opaque resets the accent policy, not the DWM backdrop.
        window.set_background_appearance(WindowBackgroundAppearance::Opaque);
        let _ = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                std::ptr::from_ref(&DWMSBT_NONE).cast(),
                size_of_val(&DWMSBT_NONE) as u32,
            )
        };
    }
    state.request.set(Some((light, solid)));
    state.appearance.set(resolved);
    resolved
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scheduled_clock_rearm_keeps_only_unpaired_suspend() {
        let secs = Duration::from_secs;
        let first = resume_events(secs(60));
        simulate_sleep(secs(59), secs(61));
        assert_eq!(first.borrow().crossed_deadline(), Some(true));

        suspend(secs(80));
        let early = resume_events(secs(120));
        assert!(!early.has_changed().unwrap());
        resume(secs(90));
        assert!(early.has_changed().unwrap());
        assert_eq!(early.borrow().crossed_deadline(), Some(false));

        suspend(secs(110));
        let late = resume_events(secs(120));
        resume(secs(121));
        assert!(late.has_changed().unwrap());
        assert_eq!(late.borrow().crossed_deadline(), Some(true));

        let next = resume_events(secs(120));
        assert_eq!(next.borrow().crossed_deadline(), None);
    }

    #[test]
    fn scheduled_clock_ignores_duplicate_power_messages_and_resets_on_rearm() {
        let secs = Duration::from_secs;
        let events = resume_events(secs(60));
        suspend(secs(59));
        suspend(secs(61));
        assert!(!events.has_changed().unwrap());
        resume(secs(62));
        assert!(events.has_changed().unwrap());
        assert_eq!(events.borrow().crossed_deadline(), Some(true));

        let mut next = resume_events(secs(120));
        resume(secs(63));
        assert!(!next.has_changed().unwrap());
        assert_eq!(next.borrow().crossed_deadline(), None);
        simulate_sleep(secs(90), secs(95));
        assert_eq!(next.borrow_and_update().crossed_deadline(), Some(false));
        resume(secs(121));
        assert!(!next.has_changed().unwrap());
        assert_eq!(next.borrow().crossed_deadline(), Some(false));
    }

    #[test]
    fn startup_claims_are_isolated_by_profile_and_released_after_failure() -> Result<()> {
        let home = tempfile::tempdir()?;
        let a = home.path().join("A");
        let b = home.path().join("B");
        let first = Instance::claim(&a)?.unwrap();
        // Windows mutexes are recursive on one thread. Use a different thread
        // to exercise concurrent startup without sleeping or opening a window.
        let alias = home.path().join("b/../a");
        std::thread::scope(|scope| {
            scope.spawn(|| {
                assert!(Instance::claim_with_timeout(&alias, 0).is_err());
                assert!(Instance::claim_with_timeout(&b, 0).unwrap().is_some());
            });
        });
        drop(first);
        let restarted =
            std::thread::spawn(move || Instance::claim_with_timeout(&a, 0).map(|i| i.is_some()));
        assert!(restarted.join().unwrap()?);
        Ok(())
    }

    #[test]
    fn high_contrast_keeps_system_selection_and_text_on_a_solid_window() {
        let appearance = Appearance::resolve(
            Some(true),
            || Contrast::from_colorrefs(0x332211, 0xffeecc, 0x4080ff, 0x110000),
            || panic!("high contrast must not enable a backdrop"),
        );
        assert!(!appearance.mica);
        let colors = appearance.contrast.unwrap();
        assert_eq!(colors.background, 0x112233);
        assert_eq!(colors.text, 0xcceeff);
        assert_eq!(colors.highlight, 0xff8040);
        assert_eq!(colors.selected_text, 0x000011);
    }

    #[test]
    fn unknown_contrast_never_exposes_a_transparent_root() {
        let appearance = Appearance::resolve(None, || unreachable!(), || true);
        assert!(!appearance.mica);
    }

    #[test]
    fn material_resolves_again_after_effects_contrast_and_readback_changes() {
        let os = OSVERSIONINFOEXW {
            dwMajorVersion: 10,
            dwBuildNumber: 22621,
            wProductType: VER_NT_WORKSTATION as u8,
            ..Default::default()
        };
        let mica = Some(DWMSBT_MAINWINDOW);
        let allowed = Some(false);
        let on = Some(true);
        for (contrast, effects, readback, expected) in [
            (allowed, on, mica, true),
            (allowed, Some(false), mica, false),
            (allowed, None, mica, false),
            (allowed, on, mica, true),
            (Some(true), on, mica, false),
            (None, on, mica, false),
            (allowed, on, Some(DWMSBT_NONE), false),
            (allowed, on, mica, true),
        ] {
            let appearance = Appearance::resolve(
                contrast,
                || Contrast::from_colorrefs(0, 0xffffff, 0xffffff, 0),
                || try_mica(Some(&os), || effects, || readback),
            );
            assert_eq!(appearance.mica, expected);
            let chrome = crate::theme::Sky::new(false, appearance.contrast).chrome(appearance.mica);
            assert_eq!(chrome.root.a, if expected { 0. } else { 1. });
            assert_eq!(chrome.label.a, if expected { 0.82 } else { 1. });
        }
    }

    #[test]
    fn mica_requires_a_supported_desktop_effects_and_matching_dwm_readback() {
        let mut version = OSVERSIONINFOEXW {
            dwMajorVersion: 10,
            dwBuildNumber: 22621,
            wProductType: VER_NT_WORKSTATION as u8,
            ..Default::default()
        };
        let supported = |os: Option<&OSVERSIONINFOEXW>, effects, backdrop| {
            try_mica(os, || effects, || backdrop)
        };
        let mica = Some(DWMSBT_MAINWINDOW);
        assert!(supported(Some(&version), Some(true), mica));
        assert!(!supported(None, Some(true), mica));
        assert!(!supported(Some(&version), None, mica));
        assert!(!supported(Some(&version), Some(false), mica));
        assert!(!supported(Some(&version), Some(true), None));
        assert!(!supported(Some(&version), Some(true), Some(DWMSBT_NONE)));
        version.wProductType = 3; // Server, not a Windows 11 client.
        assert!(!supported(Some(&version), Some(true), mica));
        version.wProductType = VER_NT_WORKSTATION as u8;
        for build in [19045, 22000, 22620] {
            version.dwBuildNumber = build;
            assert!(!supported(Some(&version), Some(true), mica));
        }
    }
}
