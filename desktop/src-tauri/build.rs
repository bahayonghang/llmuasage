fn main() {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os == "windows" && target_env == "msvc" {
        // `aws-lc-sys` (via `llmusage`) exports jitterentropy symbols on Windows MSVC,
        // causing `link.exe` to generate `.lib`/`.exp` files and emit localized
        // `linker_messages` stdout warnings on linked desktop targets.
        for flag in ["/NOIMPLIB", "/NOEXP"] {
            println!("cargo::rustc-link-arg={flag}");
        }
    }

    tauri_build::build();
}
