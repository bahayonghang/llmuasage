//! Native source picker. Dispatch after GPUI releases its view borrow, as
//! for the CSV modal dialog. Never default to a remembered source directory.
use std::path::PathBuf;

use anyhow::{Context, Result, ensure};
use async_channel::{Receiver, Sender};
use gpui::{PathPromptOptions, Window};
use windows::{
    Win32::{
        Foundation::{ERROR_CANCELLED, HWND, LPARAM, WPARAM},
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
        UI::{
            Shell::{
                FOS_ALLOWMULTISELECT, FOS_DONTADDTORECENT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM,
                FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog,
                IFileOpenDialog, IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
            },
            WindowsAndMessaging::PostMessageW,
        },
    },
    core::{HRESULT, HSTRING},
};

type Selection = Result<Option<Vec<PathBuf>>>;

pub(super) struct Request {
    options: PathPromptOptions,
    reply: Sender<Selection>,
}

pub(crate) fn prompt(window: &Window, options: PathPromptOptions) -> Result<Receiver<Selection>> {
    let hwnd = super::native_handle(window).context("Missing picker owner")?;
    let state = super::window_state(hwnd).context("Picker owner closed")?;
    let (reply, result) = async_channel::bounded(1);
    unsafe { PostMessageW(Some(hwnd), super::PICK_SOURCE, WPARAM(0), LPARAM(0))? };
    state.picker.set(Some(Request { options, reply }));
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
        let mut flags =
            FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR | FOS_DONTADDTORECENT;
        flags |= if self.options.directories {
            FOS_PICKFOLDERS
        } else {
            FOS_FILEMUSTEXIST
        };
        if self.options.multiple {
            flags |= FOS_ALLOWMULTISELECT;
        }
        // GPUI initializes OLE on this thread. The owner remains alive during
        // Show and each shell-allocated path is released before returning.
        unsafe {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let folder: IShellItem =
                SHCreateItemFromParsingName(&HSTRING::from(start.as_os_str()), None)?;
            dialog.SetOptions(flags)?;
            dialog.SetFolder(&folder)?;
            if let Some(label) = &self.options.prompt {
                dialog.SetOkButtonLabel(&HSTRING::from(label.as_str()))?;
            }
            if let Err(error) = dialog.Show(Some(owner)) {
                const FACILITY_WIN32: u32 = 7;
                if error.code() == HRESULT::from_components(1, FACILITY_WIN32, ERROR_CANCELLED.0) {
                    return Ok(None);
                }
                return Err(error.into());
            }
            let selected = dialog.GetResults()?;
            let count = selected.GetCount()?;
            ensure!((1..=16).contains(&count), "Unexpected selection count");
            let mut paths = Vec::with_capacity(count as usize);
            for index in 0..count {
                let value = selected
                    .GetItemAt(index)?
                    .GetDisplayName(SIGDN_FILESYSPATH)?;
                let path = value.to_string();
                CoTaskMemFree(Some(value.0.cast()));
                paths.push(PathBuf::from(path?));
            }
            Ok(Some(paths))
        }
    }
}
