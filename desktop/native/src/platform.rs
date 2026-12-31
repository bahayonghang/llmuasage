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
    DWM_SYSTEMBACKDROP_TYPE, DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TABBEDWINDOW,
    DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DEFAULT, DwmGetWindowAttribute, DwmSetWindowAttribute,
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
            controller: RefCell::new(MaterialController::default()),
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
                        state.controller.borrow_mut().invalidate();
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
    controller: RefCell<MaterialController>,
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
        if message == WM_DWMCOMPOSITIONCHANGED {
            state.controller.borrow_mut().composition_changed();
        } else {
            state.controller.borrow_mut().invalidate();
        }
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

use crate::prefs::Backdrop;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EffectiveMaterial {
    Mica,
    MicaAlt,
    Acrylic,
    #[default]
    Solid,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SolidBacking {
    #[default]
    Opaque,
    InstantMica,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MaterialReason {
    Active,
    HighContrast,
    HighContrastUnknown,
    PreferencesDamaged,
    SystemTransparencyOff,
    #[default]
    SystemTransparencyUnknown,
    ReduceTransparency,
    OledPureBlack,
    UnsupportedOs,
    UserSelectedSolid,
    DwmFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaterialRequest {
    pub light: bool,
    pub oled: bool,
    pub preferred: Backdrop,
    pub reduce_transparency: bool,
    pub solid_cleartype: bool,
    pub damaged: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Appearance {
    pub preferred: Backdrop,
    pub effective: EffectiveMaterial,
    pub backing: SolidBacking,
    pub reason: MaterialReason,
    pub win11_supported: bool,
    pub contrast: Option<Contrast>,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            preferred: Backdrop::Mica,
            effective: EffectiveMaterial::Solid,
            backing: SolidBacking::Opaque,
            reason: MaterialReason::SystemTransparencyUnknown,
            win11_supported: false,
            contrast: None,
        }
    }
}

impl Appearance {
    pub const fn is_translucent(self) -> bool {
        !matches!(self.effective, EffectiveMaterial::Solid)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Contrast {
    pub background: u32,
    pub text: u32,
    pub highlight: u32,
    pub selected_text: u32,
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

pub(crate) fn is_win11_22621(os: Option<&OSVERSIONINFOEXW>) -> bool {
    os.is_some_and(|v| {
        v.dwMajorVersion == 10
            && v.dwMinorVersion == 0
            && u32::from(v.wProductType) == VER_NT_WORKSTATION
            && v.dwBuildNumber >= 22621
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AppliedBackdrop {
    Opaque,
    Mica,
    MicaAlt,
    Acrylic,
}

impl AppliedBackdrop {
    fn dwm_type(self) -> DWM_SYSTEMBACKDROP_TYPE {
        match self {
            Self::Opaque => DWMSBT_NONE,
            Self::Mica => DWMSBT_MAINWINDOW,
            Self::MicaAlt => DWMSBT_TABBEDWINDOW,
            Self::Acrylic => DWMSBT_TRANSIENTWINDOW,
        }
    }
}

trait DwmOps {
    fn high_contrast(&mut self) -> Option<bool>;
    fn system_colors(&mut self) -> Contrast;
    fn advanced_effects(&mut self) -> Option<bool>;
    fn set_dark_mode(&mut self, dark: bool) -> bool;
    fn apply_backdrop(&mut self, target: AppliedBackdrop) -> Option<DWM_SYSTEMBACKDROP_TYPE>;
    fn restore_default_corners(&mut self);
}

#[derive(Default)]
struct MaterialController {
    cached_request: Option<MaterialRequest>,
    cached_appearance: Appearance,
    applied: Option<AppliedBackdrop>,
}

impl MaterialController {
    fn invalidate(&mut self) {
        self.cached_request = None;
    }

    fn composition_changed(&mut self) {
        self.cached_request = None;
        self.applied = None;
    }

    fn resolve_target(
        req: MaterialRequest,
        win11: bool,
        high_contrast: Option<bool>,
        effects: impl FnOnce() -> Option<bool>,
    ) -> Result<
        (
            AppliedBackdrop,
            EffectiveMaterial,
            SolidBacking,
            MaterialReason,
        ),
        MaterialReason,
    > {
        // Strict fail-closed R1 precedence order.
        match high_contrast {
            Some(true) => return Err(MaterialReason::HighContrast),
            None => return Err(MaterialReason::HighContrastUnknown),
            Some(false) => {}
        }
        if req.damaged {
            return Err(MaterialReason::PreferencesDamaged);
        }
        match effects() {
            Some(false) => return Err(MaterialReason::SystemTransparencyOff),
            None => return Err(MaterialReason::SystemTransparencyUnknown),
            Some(true) => {}
        }
        if req.reduce_transparency {
            return Err(MaterialReason::ReduceTransparency);
        }
        if req.oled {
            return Err(MaterialReason::OledPureBlack);
        }
        if !win11 {
            return Err(MaterialReason::UnsupportedOs);
        }
        Ok(match req.preferred {
            Backdrop::Mica => (
                AppliedBackdrop::Mica,
                EffectiveMaterial::Mica,
                SolidBacking::Opaque,
                MaterialReason::Active,
            ),
            Backdrop::MicaAlt => (
                AppliedBackdrop::MicaAlt,
                EffectiveMaterial::MicaAlt,
                SolidBacking::Opaque,
                MaterialReason::Active,
            ),
            Backdrop::Acrylic => (
                AppliedBackdrop::Acrylic,
                EffectiveMaterial::Acrylic,
                SolidBacking::Opaque,
                MaterialReason::Active,
            ),
            Backdrop::Solid if req.solid_cleartype => (
                AppliedBackdrop::Opaque,
                EffectiveMaterial::Solid,
                SolidBacking::Opaque,
                MaterialReason::UserSelectedSolid,
            ),
            Backdrop::Solid => (
                AppliedBackdrop::Mica,
                EffectiveMaterial::Solid,
                SolidBacking::InstantMica,
                MaterialReason::UserSelectedSolid,
            ),
        })
    }

    fn apply(
        &mut self,
        os: Option<&OSVERSIONINFOEXW>,
        req: MaterialRequest,
        ops: &mut impl DwmOps,
    ) -> Appearance {
        if self.cached_request == Some(req) {
            return self.cached_appearance;
        }
        let win11 = is_win11_22621(os);
        let contrast_state = ops.high_contrast();
        let contrast = (contrast_state == Some(true)).then(|| ops.system_colors());
        let dark = (!req.light || req.oled) && contrast_state == Some(false);
        let dark_ok = ops.set_dark_mode(dark);
        let previous_applied = self.applied;

        let mut next_applied = AppliedBackdrop::Opaque;
        let resolved =
            match Self::resolve_target(req, win11, contrast_state, || ops.advanced_effects()) {
                Err(reason) => {
                    let mut final_reason = reason;
                    let applied_now =
                        if previous_applied.is_some_and(|p| p != AppliedBackdrop::Opaque) {
                            if ops.apply_backdrop(AppliedBackdrop::Opaque)
                                == Some(AppliedBackdrop::Opaque.dwm_type())
                            {
                                Some(AppliedBackdrop::Opaque)
                            } else {
                                final_reason = MaterialReason::DwmFailed;
                                None
                            }
                        } else {
                            Some(AppliedBackdrop::Opaque)
                        };
                    if previous_applied == Some(AppliedBackdrop::Acrylic) {
                        ops.restore_default_corners();
                    }
                    self.applied = applied_now;
                    Appearance {
                        preferred: req.preferred,
                        effective: EffectiveMaterial::Solid,
                        backing: SolidBacking::Opaque,
                        reason: final_reason,
                        win11_supported: win11,
                        contrast,
                    }
                }
                Ok((target, effective, backing, reason)) => {
                    let mut ok = dark_ok;
                    if ok {
                        let expected = target.dwm_type();
                        if self.applied != Some(target) {
                            next_applied = target;
                            ok = ops.apply_backdrop(target) == Some(expected);
                        } else {
                            next_applied = target;
                        }
                    }
                    if ok {
                        if previous_applied == Some(AppliedBackdrop::Acrylic)
                            && target != AppliedBackdrop::Acrylic
                        {
                            ops.restore_default_corners();
                        }
                        self.applied = Some(next_applied);
                        Appearance {
                            preferred: req.preferred,
                            effective,
                            backing,
                            reason,
                            win11_supported: win11,
                            contrast: None,
                        }
                    } else {
                        let rollback_ok = ops.apply_backdrop(AppliedBackdrop::Opaque)
                            == Some(AppliedBackdrop::Opaque.dwm_type());
                        if previous_applied == Some(AppliedBackdrop::Acrylic)
                            || next_applied == AppliedBackdrop::Acrylic
                        {
                            ops.restore_default_corners();
                        }
                        self.applied = rollback_ok.then_some(AppliedBackdrop::Opaque);
                        Appearance {
                            preferred: req.preferred,
                            effective: EffectiveMaterial::Solid,
                            backing: SolidBacking::Opaque,
                            reason: MaterialReason::DwmFailed,
                            win11_supported: win11,
                            contrast: None,
                        }
                    }
                }
            };
        self.cached_request = Some(req);
        self.cached_appearance = resolved;
        resolved
    }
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

fn set_dwm_backdrop(hwnd: HWND, value: DWM_SYSTEMBACKDROP_TYPE) -> bool {
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE,
            (&raw const value).cast(),
            size_of_val(&value) as u32,
        )
    }
    .is_ok()
}

struct LiveDwm<'a> {
    hwnd: HWND,
    window: &'a mut Window,
    effects: Option<&'a Effects>,
}

impl DwmOps for LiveDwm<'_> {
    fn high_contrast(&mut self) -> Option<bool> {
        high_contrast()
    }

    fn system_colors(&mut self) -> Contrast {
        system_colors()
    }

    fn advanced_effects(&mut self) -> Option<bool> {
        self.effects
            .and_then(|e| e.settings.AdvancedEffectsEnabled().ok())
    }

    fn set_dark_mode(&mut self, dark: bool) -> bool {
        let dark = BOOL::from(dark);
        unsafe {
            DwmSetWindowAttribute(
                self.hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&raw const dark).cast(),
                size_of_val(&dark) as u32,
            )
        }
        .is_ok()
    }

    fn apply_backdrop(&mut self, target: AppliedBackdrop) -> Option<DWM_SYSTEMBACKDROP_TYPE> {
        match target {
            AppliedBackdrop::Opaque => {
                // GPUI's Opaque resets the accent policy, not the DWM backdrop.
                self.window
                    .set_background_appearance(WindowBackgroundAppearance::Opaque);
                if !set_dwm_backdrop(self.hwnd, DWMSBT_NONE) {
                    return None;
                }
            }
            AppliedBackdrop::Mica => {
                self.window
                    .set_background_appearance(WindowBackgroundAppearance::MicaBackdrop);
                if !set_dwm_backdrop(self.hwnd, DWMSBT_MAINWINDOW) {
                    return None;
                }
            }
            AppliedBackdrop::MicaAlt => {
                self.window
                    .set_background_appearance(WindowBackgroundAppearance::MicaAltBackdrop);
                if !set_dwm_backdrop(self.hwnd, DWMSBT_TABBEDWINDOW) {
                    return None;
                }
            }
            AppliedBackdrop::Acrylic => {
                // Never use WindowBackgroundAppearance::Blurred: upstream GPUI 0.3.0
                // maps Blurred to legacy undocumented SetWindowCompositionAttribute
                // instead of documented Win11 DWMSBT_TRANSIENTWINDOW.
                self.window
                    .set_background_appearance(WindowBackgroundAppearance::MicaBackdrop);
                if !set_dwm_backdrop(self.hwnd, DWMSBT_TRANSIENTWINDOW) {
                    return None;
                }
            }
        }
        backdrop(self.hwnd)
    }

    fn restore_default_corners(&mut self) {
        let corner = DWMWCP_DEFAULT;
        let _ = unsafe {
            DwmSetWindowAttribute(
                self.hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&raw const corner).cast(),
                size_of_val(&corner) as u32,
            )
        };
    }
}

pub fn invalidate_appearance(window: &Window) {
    if let Some(state) = native_handle(window).and_then(window_state) {
        state.controller.borrow_mut().invalidate();
    }
}

pub fn appearance(window: &mut Window, req: MaterialRequest) -> Appearance {
    let Some((hwnd, state)) = native_handle(window).and_then(|h| window_state(h).map(|s| (h, s)))
    else {
        let contrast_state = high_contrast();
        let contrast = (contrast_state == Some(true)).then(system_colors);
        return Appearance {
            preferred: req.preferred,
            effective: EffectiveMaterial::Solid,
            backing: SolidBacking::Opaque,
            reason: if contrast_state == Some(true) {
                MaterialReason::HighContrast
            } else if contrast_state.is_none() {
                MaterialReason::HighContrastUnknown
            } else {
                MaterialReason::UnsupportedOs
            },
            win11_supported: false,
            contrast,
        };
    };
    let mut ops = LiveDwm {
        hwnd,
        window,
        effects: state.effects.as_ref(),
    };
    state
        .controller
        .borrow_mut()
        .apply(state.version.as_ref(), req, &mut ops)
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

    #[derive(Default)]
    struct FakeDwm {
        contrast: Option<bool>,
        effects: Option<bool>,
        dark_ok: bool,
        readback_override: Option<Option<DWM_SYSTEMBACKDROP_TYPE>>,
        dark_writes: Vec<bool>,
        applied_calls: Vec<AppliedBackdrop>,
        corner_restores: usize,
    }

    impl FakeDwm {
        fn healthy() -> Self {
            Self {
                contrast: Some(false),
                effects: Some(true),
                dark_ok: true,
                ..Default::default()
            }
        }
    }

    impl DwmOps for FakeDwm {
        fn high_contrast(&mut self) -> Option<bool> {
            self.contrast
        }

        fn system_colors(&mut self) -> Contrast {
            Contrast::from_colorrefs(0x332211, 0xffeecc, 0x4080ff, 0x110000)
        }

        fn advanced_effects(&mut self) -> Option<bool> {
            self.effects
        }

        fn set_dark_mode(&mut self, dark: bool) -> bool {
            self.dark_writes.push(dark);
            self.dark_ok
        }

        fn apply_backdrop(&mut self, target: AppliedBackdrop) -> Option<DWM_SYSTEMBACKDROP_TYPE> {
            self.applied_calls.push(target);
            self.readback_override
                .unwrap_or_else(|| Some(target.dwm_type()))
        }

        fn restore_default_corners(&mut self) {
            self.corner_restores += 1;
        }
    }

    fn win11() -> OSVERSIONINFOEXW {
        OSVERSIONINFOEXW {
            dwMajorVersion: 10,
            dwBuildNumber: 22621,
            wProductType: VER_NT_WORKSTATION as u8,
            ..Default::default()
        }
    }

    fn req(preferred: Backdrop) -> MaterialRequest {
        MaterialRequest {
            light: false,
            oled: false,
            preferred,
            reduce_transparency: false,
            solid_cleartype: false,
            damaged: false,
        }
    }

    #[test]
    fn r1_precedence_enforces_all_ten_fail_closed_tiers_and_keeps_saved_preference() {
        let os = win11();
        let mut ctrl = MaterialController::default();

        // 1. High contrast beats everything (even OLED and damaged).
        let mut ops = FakeDwm {
            contrast: Some(true),
            effects: Some(false),
            dark_ok: true,
            ..Default::default()
        };
        let hc = ctrl.apply(
            Some(&os),
            MaterialRequest {
                oled: true,
                damaged: true,
                ..req(Backdrop::Acrylic)
            },
            &mut ops,
        );
        assert_eq!(hc.effective, EffectiveMaterial::Solid);
        assert_eq!(hc.reason, MaterialReason::HighContrast);
        assert_eq!(hc.preferred, Backdrop::Acrylic);
        let colors = hc.contrast.unwrap();
        assert_eq!(colors.background, 0x112233);
        assert_eq!(colors.text, 0xcceeff);

        // 2. Unknown high contrast fails closed.
        ops.contrast = None;
        ctrl.invalidate();
        let r = ctrl.apply(Some(&os), req(Backdrop::Mica), &mut ops);
        assert_eq!(r.reason, MaterialReason::HighContrastUnknown);
        assert_eq!(r.effective, EffectiveMaterial::Solid);

        // 3. Damaged prefs reported distinctly from user Solid.
        ops.contrast = Some(false);
        ops.effects = Some(false);
        let r = ctrl.apply(
            Some(&os),
            MaterialRequest {
                damaged: true,
                ..req(Backdrop::MicaAlt)
            },
            &mut ops,
        );
        assert_eq!(r.reason, MaterialReason::PreferencesDamaged);
        assert_eq!(r.preferred, Backdrop::MicaAlt);

        // 4. System transparency off.
        let r = ctrl.apply(Some(&os), req(Backdrop::Mica), &mut ops);
        assert_eq!(r.reason, MaterialReason::SystemTransparencyOff);

        // 5. System transparency unknown.
        ops.effects = None;
        ctrl.invalidate();
        let r = ctrl.apply(Some(&os), req(Backdrop::Mica), &mut ops);
        assert_eq!(r.reason, MaterialReason::SystemTransparencyUnknown);

        // 6. App reduce transparency.
        ops.effects = Some(true);
        let r = ctrl.apply(
            Some(&os),
            MaterialRequest {
                reduce_transparency: true,
                ..req(Backdrop::Acrylic)
            },
            &mut ops,
        );
        assert_eq!(r.reason, MaterialReason::ReduceTransparency);
        assert_eq!(r.preferred, Backdrop::Acrylic);

        // 7. OLED Pure Black forces solid while keeping preferred backdrop.
        let r = ctrl.apply(
            Some(&os),
            MaterialRequest {
                oled: true,
                light: true,
                ..req(Backdrop::MicaAlt)
            },
            &mut ops,
        );
        assert_eq!(r.reason, MaterialReason::OledPureBlack);
        assert_eq!(r.preferred, Backdrop::MicaAlt);
        assert_eq!(ops.dark_writes.last().copied(), Some(true));

        // 8. Win10 / unknown / server OS forces Solid.
        for bad in [
            None,
            Some(OSVERSIONINFOEXW {
                dwMajorVersion: 10,
                dwBuildNumber: 19045,
                wProductType: VER_NT_WORKSTATION as u8,
                ..Default::default()
            }),
            Some(OSVERSIONINFOEXW {
                dwMajorVersion: 10,
                dwBuildNumber: 22621,
                wProductType: 3,
                ..Default::default()
            }),
        ] {
            ctrl.invalidate();
            let r = ctrl.apply(bad.as_ref(), req(Backdrop::Mica), &mut ops);
            assert_eq!(r.reason, MaterialReason::UnsupportedOs);
            assert!(!r.win11_supported);
        }

        // 9. Clearing overrides restores saved preference on Win11.
        let r = ctrl.apply(Some(&os), req(Backdrop::MicaAlt), &mut ops);
        assert_eq!(r.effective, EffectiveMaterial::MicaAlt);
        assert_eq!(r.reason, MaterialReason::Active);
        assert!(r.win11_supported);

        // 10. DWM readback mismatch falls back to Opaque Solid and recovers later.
        ops.readback_override = Some(Some(DWMSBT_NONE));
        let r = ctrl.apply(Some(&os), req(Backdrop::Acrylic), &mut ops);
        assert_eq!(r.effective, EffectiveMaterial::Solid);
        assert_eq!(r.backing, SolidBacking::Opaque);
        assert_eq!(r.reason, MaterialReason::DwmFailed);
        ops.readback_override = None;
        ctrl.invalidate();
        let r = ctrl.apply(Some(&os), req(Backdrop::Acrylic), &mut ops);
        assert_eq!(r.effective, EffectiveMaterial::Acrylic);
        assert_eq!(r.reason, MaterialReason::Active);
    }

    #[test]
    fn consecutive_same_window_switches_restore_corners_and_respect_cache_invalidation() {
        let os = win11();
        let mut ctrl = MaterialController::default();
        let mut ops = FakeDwm::healthy();

        let mica = ctrl.apply(Some(&os), req(Backdrop::Mica), &mut ops);
        assert_eq!(mica.effective, EffectiveMaterial::Mica);
        assert_eq!(ops.applied_calls, [AppliedBackdrop::Mica]);
        let chrome = crate::theme::Sky::new(false, false, mica.contrast).chrome(mica.effective, 50);
        assert_eq!(chrome.root.a, 0.);
        assert!(chrome.strip.a > 0. && chrome.strip.a < 1.);
        assert!(chrome.content.a > chrome.strip.a && chrome.content.a < 1.);

        // Identical request hits cache without re-invoking DWM.
        ctrl.apply(Some(&os), req(Backdrop::Mica), &mut ops);
        assert_eq!(ops.dark_writes.len(), 1);

        // Invalidation forces dark-mode resync even with identical request.
        ctrl.invalidate();
        ctrl.apply(Some(&os), req(Backdrop::Mica), &mut ops);
        assert_eq!(ops.dark_writes.len(), 2);

        // Same-theme transitions apply immediately (not swallowed by old (light, solid) cache).
        let alt = ctrl.apply(Some(&os), req(Backdrop::MicaAlt), &mut ops);
        assert_eq!(alt.effective, EffectiveMaterial::MicaAlt);
        assert_eq!(
            ops.applied_calls.last().copied(),
            Some(AppliedBackdrop::MicaAlt)
        );

        let acrylic = ctrl.apply(Some(&os), req(Backdrop::Acrylic), &mut ops);
        assert_eq!(acrylic.effective, EffectiveMaterial::Acrylic);
        assert_eq!(
            ops.applied_calls.last().copied(),
            Some(AppliedBackdrop::Acrylic)
        );
        assert_eq!(ops.corner_restores, 0);

        // Leaving Acrylic must restore DWMWCP_DEFAULT corners.
        let instant = ctrl.apply(Some(&os), req(Backdrop::Solid), &mut ops);
        assert_eq!(instant.effective, EffectiveMaterial::Solid);
        assert_eq!(instant.backing, SolidBacking::InstantMica);
        assert_eq!(instant.reason, MaterialReason::UserSelectedSolid);
        assert_eq!(ops.corner_restores, 1);

        let cleartype = ctrl.apply(
            Some(&os),
            MaterialRequest {
                solid_cleartype: true,
                ..req(Backdrop::Solid)
            },
            &mut ops,
        );
        assert_eq!(cleartype.effective, EffectiveMaterial::Solid);
        assert_eq!(cleartype.backing, SolidBacking::Opaque);
        assert_eq!(
            ops.applied_calls.last().copied(),
            Some(AppliedBackdrop::Opaque)
        );
        let solid_chrome = crate::theme::Sky::new(false, false, cleartype.contrast)
            .chrome(cleartype.effective, 50);
        assert_eq!(solid_chrome.root.a, 1.);
        assert_eq!(solid_chrome.strip.a, 1.);
        assert_eq!(solid_chrome.content.a, 1.);
    }
}
