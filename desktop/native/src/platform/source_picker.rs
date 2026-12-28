//! Owned, process-local Windows common dialogs. Dispatch after GPUI releases
//! the view borrow. Start in Documents and never modify the current directory.
use std::{cell::Cell, ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};

use anyhow::{Context, Result, ensure};
use async_channel::{Receiver, Sender};
use gpui::Window;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        System::Com::CoTaskMemFree,
        UI::{
            Controls::Dialogs::{
                CommDlgExtendedError, GetOpenFileNameW, OFN_DONTADDTORECENT, OFN_ENABLESIZING,
                OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR,
                OFN_PATHMUSTEXIST, OPENFILENAMEW,
            },
            Shell::{
                BFFM_INITIALIZED, BFFM_SELCHANGED, BFFM_SETSELECTIONW, BIF_EDITBOX,
                BIF_NEWDIALOGSTYLE, BIF_NONEWFOLDERBUTTON, BIF_RETURNONLYFSDIRS, BROWSEINFOW,
                Common::ITEMIDLIST, GPFIDL_DEFAULT, SHBrowseForFolderW, SHGetPathFromIDListEx,
            },
            WindowsAndMessaging::{PostMessageW, SendMessageW},
        },
    },
    core::{HSTRING, PCWSTR, PWSTR, w},
};

type Selection = Result<Option<PathBuf>>;

pub(super) struct Request {
    file: bool,
    prompt: &'static str,
    reply: Sender<Selection>,
}

pub(crate) fn prompt(
    window: &Window,
    file: bool,
    prompt: &'static str,
) -> Result<Receiver<Selection>> {
    let hwnd = super::native_handle(window).context("Missing picker owner")?;
    let state = super::window_state(hwnd).context("Picker owner closed")?;
    let (reply, result) = async_channel::bounded(1);
    unsafe { PostMessageW(Some(hwnd), super::PICK_SOURCE, WPARAM(0), LPARAM(0))? };
    state.picker.set(Some(Request {
        file,
        prompt,
        reply,
    }));
    Ok(result)
}

impl Request {
    pub(super) fn run(self, owner: HWND) {
        if !self.reply.is_closed() {
            let _ = self.reply.try_send(self.select(owner));
        }
    }

    fn select(&self, owner: HWND) -> Selection {
        let profile = PathBuf::from(std::env::var_os("USERPROFILE").context("Missing profile")?);
        ensure!(profile.is_absolute(), "Invalid profile");
        let docs = profile.join("Documents");
        let start = if docs.is_dir() { docs } else { profile };
        let start = HSTRING::from(start.as_os_str());
        let prompt = HSTRING::from(self.prompt);
        if self.file {
            select_file(owner, &start, &prompt)
        } else {
            select_folder(owner, &start, &prompt)
        }
    }
}

fn decode(units: &[u16]) -> Option<PathBuf> {
    let end = units.iter().position(|unit| *unit == 0)?;
    let path = PathBuf::from(OsString::from_wide(&units[..end]));
    path.is_absolute().then_some(path)
}

fn select_file(owner: HWND, start: &HSTRING, prompt: &HSTRING) -> Selection {
    let mut path = vec![0u16; 32_768];
    let mut picker = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrTitle: PCWSTR(prompt.as_ptr()),
        lpstrFilter: w!("SQLite\0*.*\0"),
        nFilterIndex: 1,
        lpstrFile: PWSTR(path.as_mut_ptr()),
        nMaxFile: path.len() as u32,
        lpstrInitialDir: PCWSTR(start.as_ptr()),
        Flags: OFN_EXPLORER
            | OFN_ENABLESIZING
            | OFN_HIDEREADONLY
            | OFN_NOCHANGEDIR
            | OFN_DONTADDTORECENT
            | OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    // These strings, owner and writable buffer outlive the modal loop.
    if !unsafe { GetOpenFileNameW(&mut picker) }.as_bool() {
        ensure!(
            unsafe { CommDlgExtendedError() }.0 == 0,
            "File dialog failed"
        );
        return Ok(None);
    }
    Ok(Some(decode(&path).context("Invalid file")?))
}

struct InitialFolder<'a> {
    path: &'a HSTRING,
    confirmed: Cell<bool>,
}

// SAFETY: The supplied PIDL must be valid for the duration of this call.
unsafe fn folder_path(item: *const ITEMIDLIST) -> Option<PathBuf> {
    let mut path = vec![0u16; 32_768];
    if item.is_null()
        || !unsafe { SHGetPathFromIDListEx(item, &mut path, GPFIDL_DEFAULT) }.as_bool()
    {
        return None;
    }
    decode(&path)
}

unsafe extern "system" fn initialize(hwnd: HWND, msg: u32, value: LPARAM, data: LPARAM) -> i32 {
    // SHBrowseForFolderW owns the modal loop on this thread. Its callbacks
    // may nest, so keep only a shared borrow and update the flag through Cell.
    let start = unsafe { &*(data.0 as *const InitialFolder<'_>) };
    if msg == BFFM_INITIALIZED {
        unsafe {
            SendMessageW(
                hwnd,
                BFFM_SETSELECTIONW,
                Some(WPARAM(1)),
                Some(LPARAM(start.path.as_ptr() as isize)),
            );
        }
    } else if msg == BFFM_SELCHANGED && !start.confirmed.get() {
        // The shell reports selection asynchronously. The return value of
        // BFFM_SETSELECTIONW does not indicate whether it reached the folder.
        if let Some(path) = unsafe { folder_path(value.0 as *const ITEMIDLIST) }
            && path
                .as_os_str()
                .eq_ignore_ascii_case(&start.path.to_os_string())
        {
            start.confirmed.set(true);
        }
    }
    0
}

fn select_folder(owner: HWND, start: &HSTRING, prompt: &HSTRING) -> Selection {
    let initial = InitialFolder {
        path: start,
        confirmed: Cell::new(false),
    };
    let mut name = [0u16; 260];
    let picker = BROWSEINFOW {
        hwndOwner: owner,
        pszDisplayName: PWSTR(name.as_mut_ptr()),
        lpszTitle: PCWSTR(prompt.as_ptr()),
        ulFlags: BIF_RETURNONLYFSDIRS | BIF_EDITBOX | BIF_NEWDIALOGSTYLE | BIF_NONEWFOLDERBUTTON,
        lpfn: Some(initialize),
        lParam: LPARAM(std::ptr::from_ref(&initial) as isize),
        ..Default::default()
    };
    // GPUI initialized OLE. Borrowed buffers live through the modal call.
    let item = unsafe { SHBrowseForFolderW(&picker) };
    if item.is_null() {
        return Ok(None);
    }
    let selected = unsafe { folder_path(item) };
    unsafe { CoTaskMemFree(Some(item.cast())) };
    ensure!(initial.confirmed.get(), "Initial directory unavailable");
    Ok(Some(selected.context("Invalid folder")?))
}
