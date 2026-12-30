//! 父进程持有真实写锁。子进程只读取临时目录，确认跳过后再请求解锁。
use std::{
    env, fs,
    io::{self, BufRead, BufReader, Read, Write},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use llmusage::{AppPaths, HolderKind, Store};

const CHILD: &str = "LLMUSAGE_TEST_SCHEDULE_READER";
const RELEASE: &str = "release schedule writer";

fn release() -> Result<()> {
    println!("{RELEASE}");
    io::stdout().flush()?;
    io::stdin().read_exact(&mut [0])?;
    Ok(())
}

pub(crate) fn exercise(
    test: &str,
    run: impl FnOnce(&Store, fn() -> Result<()>) -> Result<()>,
) -> Result<()> {
    if env::var_os(CHILD).is_some() {
        let paths = AppPaths::discover()?;
        ensure!(paths.root_dir.join("synthetic-only").is_file());
        return run(&Store::new(&paths)?, release);
    }

    let home = tempfile::tempdir()?;
    let root = home.path();
    ensure!(!root.as_os_str().as_encoded_bytes().contains(&b','));
    fs::write(root.join("synthetic-only"), b"test")?;
    fs::write(
        root.join("sync-policy.json"),
        r#"{"version":1,"sources":{"enabled":["codex"]}}"#,
    )?;
    let store = Store::new(&AppPaths::with_root(root.to_owned())?)?;
    store.bootstrap()?;
    let writer = store.acquire_worker_lock_with(Duration::ZERO, HolderKind::Cli)?;
    let exe = env::current_exe()?;
    ensure!(exe.is_file(), "missing schedule test binary");
    let mut command = Command::new(exe);
    command
        .args(["--exact", test, "--nocapture"])
        .current_dir(root)
        .env_clear()
        .env(CHILD, "1")
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("LLMUSAGE_HOME", root)
        .env("CODEX_HOME", root.join("codex"))
        .env("LLMUSAGE_CINDY_SESSION_DIRS", root.join("cindy"))
        .env("LLMUSAGE_PRICING_REFRESH", "off")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    #[cfg(windows)]
    command.env("SystemRoot", env::var_os("SystemRoot").unwrap());
    let mut child = command
        .spawn()
        .with_context(|| format!("starting isolated schedule test {test} under a worker lock"))?;
    let stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    let reader = thread::spawn(move || -> Result<()> {
        for line in BufReader::new(stdout).lines() {
            if line?.ends_with(RELEASE) {
                tx.send(())?;
            }
        }
        Ok(())
    });
    let outcome = (|| -> Result<()> {
        let timeout = Duration::from_secs(10);
        rx.recv_timeout(timeout).context("awaiting skipped ticks")?;
        drop(writer);
        child.stdin.take().unwrap().write_all(&[1])?;
        ensure!(
            matches!(
                rx.recv_timeout(timeout),
                Err(mpsc::RecvTimeoutError::Disconnected)
            ),
            "schedule test did not finish after writer release"
        );
        Ok(())
    })();
    if outcome.is_err() && child.try_wait()?.is_none() {
        child.kill()?;
    }
    let status = child.wait()?;
    reader.join().unwrap()?;
    outcome?;
    ensure!(status.success(), "isolated schedule test {test}: {status}");
    Ok(())
}
