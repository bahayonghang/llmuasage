fn main() {
    println!("cargo::rerun-if-changed=build.rs");

    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_os == "windows" && target_env == "msvc" {
        // `aws-lc-sys` exports jitterentropy symbols on Windows MSVC, which causes
        // `link.exe` to generate unused `.lib`/`.exp` files and emit localized
        // `linker_messages` stdout warnings when linking binaries and test harnesses.
        for flag in ["/NOIMPLIB", "/NOEXP"] {
            println!("cargo::rustc-link-arg={flag}");
        }
    }
}
