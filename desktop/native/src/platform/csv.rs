use std::{
    ffi::OsString,
    io::{self, Write},
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use async_channel::{Receiver, Sender};
use chrono::Utc;
use gpui::Window;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::{
            Controls::Dialogs::{
                CommDlgExtendedError, GetSaveFileNameW, OFN_DONTADDTORECENT, OFN_ENABLESIZING,
                OFN_EXPLORER, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_NOTESTFILECREATE,
                OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
            },
            WindowsAndMessaging::PostMessageW,
        },
    },
    core::{HSTRING, PCWSTR, PWSTR, w},
};

pub(super) type Response = Sender<Result<Option<PathBuf>>>;

pub(crate) struct Owner(HWND);

impl Owner {
    pub fn for_window(window: &Window) -> Option<Self> {
        super::native_handle(window).map(Self)
    }

    // Dispatch on the owning thread after GPUI releases the view borrow.
    // The modal loop can synchronously send messages back to this window.
    pub fn prompt(self) -> Result<Receiver<Result<Option<PathBuf>>>> {
        let state = super::window_state(self.0).context("Save window closed")?;
        let (send, receive) = async_channel::bounded(1);
        unsafe { PostMessageW(Some(self.0), super::SAVE_CSV, WPARAM(0), LPARAM(0))? };
        state.csv.set(Some(send));
        Ok(receive)
    }
}

pub(super) fn dialog(owner: HWND) -> Result<Option<PathBuf>> {
    let suggested = format!("llmusage-analytics-{}.csv", Utc::now().format("%Y%m%d"));
    let mut path = vec![0u16; 32_768];
    for (slot, unit) in path.iter_mut().zip(suggested.encode_utf16()) {
        *slot = unit;
    }
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let start = home.filter(|p| p.is_absolute()).map(|home| {
        let docs = home.join("Documents");
        HSTRING::from(if docs.is_dir() { docs } else { home }.as_os_str())
    });
    // Use the Windows common dialog, not a registered shell replacement.
    // Keep all input strings and the writable UTF-16 buffer alive until return.
    let mut picker = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner,
        lpstrFilter: w!("CSV\0*.csv\0"),
        nFilterIndex: 1,
        lpstrFile: PWSTR(path.as_mut_ptr()),
        nMaxFile: path.len() as u32,
        lpstrInitialDir: start
            .as_ref()
            .map_or(PCWSTR::null(), |s| PCWSTR(s.as_ptr())),
        lpstrDefExt: w!("csv"),
        Flags: OFN_EXPLORER
            | OFN_ENABLESIZING
            | OFN_HIDEREADONLY
            | OFN_NOCHANGEDIR
            | OFN_DONTADDTORECENT
            | OFN_OVERWRITEPROMPT
            | OFN_PATHMUSTEXIST
            | OFN_NOTESTFILECREATE,
        ..Default::default()
    };
    if !unsafe { GetSaveFileNameW(&mut picker) }.as_bool() {
        let code = unsafe { CommDlgExtendedError() }.0;
        ensure!(code == 0, "Save As failed: {code}");
        return Ok(None);
    }
    let end = path
        .iter()
        .position(|unit| *unit == 0)
        .context("Invalid save path")?;
    Ok(Some(OsString::from_wide(&path[..end]).into()))
}

pub fn persist(path: &Path, data: &[u8]) -> io::Result<()> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    // Don't truncate the selected file (or copy it to a recovery sidecar)
    // before the complete report is ready for an atomic replacement.
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(data)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::windows::fs::OpenOptionsExt};

    #[test]
    fn locked_destination_stays_intact_then_can_be_retried() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("使用量.csv");
        fs::write(&path, b"original")?;
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)?;
        assert!(persist(&path, b"replacement").is_err());
        assert_eq!(fs::read(&path)?, b"original");
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        drop(lock);
        persist(&path, b"replacement")?;
        assert_eq!(fs::read(path)?, b"replacement");
        Ok(())
    }
}
