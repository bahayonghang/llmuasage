//! Stand-in for the ssh executable in the isolated remote cancellation test.
#![cfg_attr(windows, windows_subsystem = "windows")]
use std::{env, fs, io::Write, thread, time::Duration};

fn main() {
    let root = env::current_dir().unwrap();
    assert_eq!(
        env::current_exe().unwrap().canonicalize().unwrap().parent(),
        Some(root.canonicalize().unwrap().as_path())
    );
    assert!(env::args().any(|arg| arg == "--emit-shards"));
    if env::args().any(|arg| arg == "broken.invalid") {
        return;
    }
    print!("{}", fs::read_to_string("stream").unwrap());
    std::io::stdout().flush().unwrap();
    if fs::read_to_string("mode").unwrap() == "pending" {
        // A complete trailer can arrive before EOF. Leave the pipe open.
        thread::sleep(Duration::from_secs(6));
        fs::write("not-stopped", b"").unwrap();
    }
}
