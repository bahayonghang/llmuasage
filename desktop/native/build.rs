//! Embeds packaging/icon.ico as icon group 1, the resource GPUI loads for its
//! window class. The linker accepts compiled .res files directly, so this needs
//! neither rc.exe nor another crate. GPUI links its own manifest the same way.
use std::{env, fs, path::Path};

const ICON: &str = "packaging/icon.ico";
const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed={ICON}");
    if env::var_os("CARGO_CFG_WINDOWS").is_none() {
        return;
    }
    let icon = fs::read(ICON).expect("cannot read the application icon");
    let out = Path::new(&env::var_os("OUT_DIR").unwrap()).join("icon.res");
    fs::write(&out, compile(&icon)).expect("cannot write the icon resource");
    println!("cargo::rustc-link-arg-bins={}", out.display());
}

fn compile(icon: &[u8]) -> Vec<u8> {
    assert_eq!(icon[..4], [0, 0, 1, 0], "{ICON} is not an icon file");
    let count = u16::from_le_bytes([icon[4], icon[5]]);
    let mut group = icon[..6].to_vec();
    let mut output = Vec::new();
    // An empty entry marks a 32-bit resource file.
    append(&mut output, 0, 0, &[]);
    for (index, entry) in (1..=count).zip(icon[6..].as_chunks::<16>().0) {
        let field = |at: usize| u32::from_le_bytes(entry[at..at + 4].try_into().unwrap()) as usize;
        let (length, offset) = (field(8), field(12));
        append(&mut output, RT_ICON, index, &icon[offset..offset + length]);
        // The group replaces each file offset with the image's resource ID.
        group.extend_from_slice(&entry[..12]);
        group.extend_from_slice(&index.to_le_bytes());
    }
    append(&mut output, RT_GROUP_ICON, 1, &group);
    output
}

// RESOURCEHEADER with ordinal type and name, followed by DWORD-aligned data.
fn append(output: &mut Vec<u8>, kind: u16, name: u16, data: &[u8]) {
    const HEADER: u32 = 32;
    const EN_US: u16 = 1033;
    output.extend_from_slice(&(data.len() as u32).to_le_bytes());
    output.extend_from_slice(&HEADER.to_le_bytes());
    for ordinal in [kind, name] {
        output.extend_from_slice(&[0xff, 0xff]);
        output.extend_from_slice(&ordinal.to_le_bytes());
    }
    let language = if kind == 0 { 0 } else { EN_US };
    output.extend_from_slice(&[0; 6]); // DataVersion and MemoryFlags
    output.extend_from_slice(&language.to_le_bytes());
    output.extend_from_slice(&[0; 8]); // Version and Characteristics
    output.extend_from_slice(data);
    output.resize(output.len().next_multiple_of(4), 0);
}
