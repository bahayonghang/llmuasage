//! Reads the resources of the executable Cargo just built for this profile.
//! GPUI loads icon group 1 at startup, so a missing or renumbered group leaves
//! the taskbar with the system default icon.
#![cfg(windows)]

use std::{os::windows::ffi::OsStrExt, path::Path};

use windows::{
    Win32::{
        Foundation::HMODULE,
        System::LibraryLoader::{
            EnumResourceNamesW, FindResourceW, LOAD_LIBRARY_AS_DATAFILE,
            LOAD_LIBRARY_AS_IMAGE_RESOURCE, LoadLibraryExW, LoadResource, LockResource,
            SizeofResource,
        },
        UI::WindowsAndMessaging::{
            DestroyIcon, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, RT_GROUP_ICON, RT_ICON,
            RT_MANIFEST,
        },
    },
    core::{BOOL, Owned, PCWSTR},
};

const SOURCE: &[u8] = include_bytes!("../packaging/icon.ico");

fn id(value: u16) -> PCWSTR {
    PCWSTR(usize::from(value) as *const u16)
}

fn executable() -> Owned<HMODULE> {
    let path: Vec<u16> = Path::new(env!("CARGO_BIN_EXE_llmusage-native"))
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    let flags = LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE;
    unsafe { Owned::new(LoadLibraryExW(PCWSTR(path.as_ptr()), None, flags).unwrap()) }
}

fn names(module: HMODULE, kind: PCWSTR) -> Vec<usize> {
    unsafe extern "system" fn visit(_: HMODULE, _: PCWSTR, name: PCWSTR, found: isize) -> BOOL {
        // EnumResourceNamesW calls back synchronously while the vector is live.
        unsafe { (*(found as *mut Vec<usize>)).push(name.0 as usize) };
        true.into()
    }
    let mut found = Vec::new();
    // An absent type is an error to Windows and an empty list to the caller.
    let _ =
        unsafe { EnumResourceNamesW(Some(module), kind, Some(visit), (&raw mut found) as isize) };
    found
}

fn resource(module: HMODULE, kind: PCWSTR, name: u16) -> Vec<u8> {
    unsafe {
        let found = FindResourceW(Some(module), id(name), kind);
        assert!(!found.is_invalid(), "missing resource {name}");
        let data = LockResource(LoadResource(Some(module), found).unwrap());
        std::slice::from_raw_parts(data.cast(), SizeofResource(Some(module), found) as usize)
            .to_vec()
    }
}

fn u16_at(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(data[at..at + 2].try_into().unwrap())
}

fn u32_at(data: &[u8], at: usize) -> usize {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as usize
}

#[test]
fn executable_has_one_icon_group_with_every_source_image() {
    let module = executable();
    assert_eq!(
        names(*module, RT_GROUP_ICON),
        [1],
        "GPUI loads icon group 1, and a second group would be another source"
    );
    let group = resource(*module, RT_GROUP_ICON, 1);
    let mut sizes = Vec::new();
    for (entry, source) in group[6..]
        .as_chunks::<14>()
        .0
        .iter()
        .zip(SOURCE[6..].as_chunks::<16>().0)
    {
        // A zero width is how the format writes 256.
        sizes.push(if entry[0] == 0 { 256 } else { entry[0].into() });
        let (length, offset) = (u32_at(source, 8), u32_at(source, 12));
        assert!(
            resource(*module, RT_ICON, u16_at(entry, 12)) == SOURCE[offset..offset + length],
            "image {} differs from packaging/icon.ico",
            sizes.last().unwrap()
        );
    }
    sizes.sort_unstable();
    assert_eq!(sizes, [16, 24, 32, 48, 64, 256]);
    assert_eq!(names(*module, RT_ICON).len(), sizes.len());
}

#[test]
fn windows_can_load_the_icon_gpui_asks_for() {
    let module = executable();
    for size in [16, 24, 32, 48, 64, 256] {
        let icon = unsafe {
            LoadImageW(
                Some((*module).into()),
                id(1),
                IMAGE_ICON,
                size,
                size,
                LR_DEFAULTCOLOR,
            )
        }
        .unwrap_or_else(|error| panic!("{size} px: {error}"));
        unsafe { DestroyIcon(HICON(icon.0)).unwrap() };
    }
}

#[test]
fn embedding_the_icon_keeps_the_gpui_manifest() {
    let module = executable();
    assert_eq!(names(*module, RT_MANIFEST), [1]);
    let manifest = String::from_utf8(resource(*module, RT_MANIFEST, 1)).unwrap();
    for setting in [
        "PerMonitorV2",
        "Microsoft.Windows.Common-Controls",
        "asInvoker",
    ] {
        assert!(manifest.contains(setting), "manifest lost {setting}");
    }
}
