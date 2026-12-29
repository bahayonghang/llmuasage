//! Avoid a disposable full-size render target when creating the workbench.
//!
//! GPUI Windows 0.3 opens a normal window with CW_USEDEFAULT. Its custom
//! titlebar triggers WM_SIZE in WM_CREATE, before SetWindowPlacement applies
//! WindowOptions. Give just that first resize the intended client size too.
//! GPUI still owns placement, frame handling and all later size changes.

use std::cell::Cell;

use gpui::{Pixels, Size, WindowBounds, WindowKind, WindowOptions};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::Threading::GetCurrentThreadId,
    UI::{
        HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
        WindowsAndMessaging::{
            CBT_CREATEWNDW, CREATESTRUCTW, CW_USEDEFAULT, CallNextHookEx, GetClassNameW,
            HCBT_CREATEWND, HHOOK, SM_CXPADDEDBORDER, SM_CXSIZEFRAME, SM_CYSIZEFRAME,
            SetWindowsHookExW, WH_CBT, WS_EX_APPWINDOW, WS_THICKFRAME,
        },
    },
};
use windows::core::Owned;

thread_local! {
    static REQUEST: Cell<Option<Size<Pixels>>> = const { Cell::new(None) };
}

pub(crate) struct InitialSize {
    _hook: Owned<HHOOK>,
}

impl Drop for InitialSize {
    fn drop(&mut self) {
        REQUEST.set(None);
    }
}

impl InitialSize {
    /// Keep this guard in the root-view closure. GPUI schedules HWND creation
    /// asynchronously, and dropping that closure also handles a failed open.
    pub(crate) fn prepare(options: &WindowOptions) -> Option<Self> {
        let WindowBounds::Windowed(bounds) = options.window_bounds.as_ref()? else {
            return None;
        };
        if options.kind != WindowKind::Normal
            || !options.titlebar.as_ref()?.appears_transparent
            || REQUEST.get().is_some()
        {
            return None;
        }

        // Only our UI thread, only until GPUI hands the new window to us.
        // If Windows declines, keep GPUI's regular initialization path.
        let hook =
            unsafe { SetWindowsHookExW(WH_CBT, Some(creating), None, GetCurrentThreadId()).ok()? };
        REQUEST.set(Some(bounds.size));
        Some(Self {
            // SAFETY: the successful registration transfers one owned handle.
            _hook: unsafe { Owned::new(hook) },
        })
    }
}

unsafe extern "system" fn creating(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HCBT_CREATEWND as i32 && REQUEST.get().is_some() {
        let hwnd = HWND(wp.0 as _);
        // SAFETY: for HCBT_CREATEWND only, Windows supplies the new HWND and
        // writable creation parameters valid for this synchronous callback.
        if let Some(event) = unsafe { (lp.0 as *const CBT_CREATEWNDW).as_ref() }
            && let Some(create) = unsafe { event.lpcs.as_mut() }
            && is_main_window(hwnd, create)
            && let Some(size) = REQUEST.take()
        {
            seed_size(hwnd, create, size);
        }
    }
    // Do not consume notifications or change their return values.
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

fn is_main_window(hwnd: HWND, create: &CREATESTRUCTW) -> bool {
    if !create.hwndParent.is_invalid()
        || !create.dwExStyle.contains(WS_EX_APPWINDOW)
        || create.style as u32 & WS_THICKFRAME.0 == 0
        || (create.cx, create.cy) != (CW_USEDEFAULT, CW_USEDEFAULT)
    {
        return false;
    }
    // This class is specific to GPUI 0.3. Other classes and future backends
    // should retain their default size.
    let mut class = [0u16; 32];
    let len = unsafe { GetClassNameW(hwnd, &mut class) };
    class
        .get(..len as usize)
        .is_some_and(|name| name.iter().copied().eq("Zed::Window".encode_utf16()))
}

fn seed_size(hwnd: HWND, create: &mut CREATESTRUCTW, size: Size<Pixels>) {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        return;
    }
    let client = size.to_device_pixels(dpi as f32 / 96.);
    // Match GPUI's custom WM_NCCALCSIZE: resize borders on the sides and
    // bottom, with the titlebar entirely inside the client area.
    let padding = unsafe { GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) };
    let side = unsafe { GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) } + padding;
    let bottom = unsafe { GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) } + padding;
    create.cx = client.width.0 + 2 * side;
    create.cy = client.height.0 + bottom;
}
