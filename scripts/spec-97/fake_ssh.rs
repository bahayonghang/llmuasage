//! Synthetic OpenSSH substitute for the isolated #111 replay only.
// Avoid creating Windows console host helpers: the Job counts each SSH child.
#![cfg_attr(windows, windows_subsystem = "windows")]
use std::{env, fs, io::Write, path::PathBuf, process, thread, time::Duration};

fn main() {
    let home = PathBuf::from(env::var_os("SSH_FIXTURE").expect("disposable fixture"));
    if let Some(log) = env::var_os("SSH_DESKTOP_LOG") {
        assert_eq!(
            env::current_exe().unwrap().canonicalize().unwrap(),
            home.join("ssh.exe").canonicalize().unwrap()
        );
        let mut file = fs::OpenOptions::new().append(true).open(log).unwrap();
        writeln!(file, "{}", process::id()).unwrap();
    }
    let args: Vec<_> = env::args().skip(1).collect();
    let pos = args.iter().position(|arg| arg == "--").unwrap();
    for option in [
        "BatchMode=yes",
        "StrictHostKeyChecking=yes",
        "UpdateHostKeys=no",
        "ClearAllForwardings=yes",
        "-T",
    ] {
        assert!(args[..pos].iter().any(|arg| arg == option));
    }
    let target = &args[pos + 1];
    assert!(target.ends_with(".invalid"));
    let mode = fs::read_to_string(home.join("mode")).unwrap();
    let mut log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(home.join("calls"))
        .unwrap();
    let remote = args[pos + 2..].join(" ");
    writeln!(log, "{remote}").unwrap();
    if mode.trim() == "banner" && remote == "llmusage remote handshake" {
        let banner = "x".repeat(4096);
        println!("{banner}");
        fs::write(home.join("banner-size"), banner.len().to_string()).unwrap();
    }
    drop(log);
    match mode.trim() {
        "slow" => thread::sleep(Duration::from_secs(60)),
        "deny" => {
            eprintln!("PRIVATE_STDERR {target} /private/key");
            process::exit(255);
        }
        _ => {}
    }
    match remote.as_str() {
        "llmusage --version" => println!("llmusage 2.2.0"),
        "llmusage remote handshake" => {
            let protocol = if mode.trim() == "mismatch" { 99 } else { 2 };
            println!(
                r#"{{"llmusage_version":"2.2.0","schema_version":25,"shard_protocol":{protocol}}}"#
            )
        }
        cmd if cmd.starts_with("llmusage sync --emit-shards") => {
            print!("{}", fs::read_to_string(home.join("shards")).unwrap());
        }
        _ => process::exit(3),
    }
}
