use std::{
    fs::OpenOptions,
    os::windows::{io::AsRawHandle, process::CommandExt},
    process::{Command, Output, Stdio},
};

use anyhow::{Context, Result};
use tempfile::TempDir;

use super::BrowserLaunchPlan;

const TEST_NAME: &str =
    "commands::serve::windows_tests::windows_browser_launcher_preserves_parent_input_mode";
const FIXTURE_ROLE: &str = "LLMUSAGE_SERVE_CONSOLE_TEST_ROLE";
const FIXTURE_MARKER: &str = "LLMUSAGE_SERVE_CONSOLE_TEST_MARKER";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const INPUT_FLAGS: u32 = 0x0007; // Processed, line and echo input.
const EXPECTED_FAILURE: &str = "intentional browser launcher fixture failure";

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetConsoleMode(handle: *mut std::ffi::c_void, mode: *mut u32) -> i32;
    fn SetConsoleMode(handle: *mut std::ffi::c_void, mode: u32) -> i32;
}

fn input_mode(console: &std::fs::File) -> Result<u32> {
    let mut mode = 0;
    // SAFETY: the live file owns a console handle and mode is writable.
    if unsafe { GetConsoleMode(console.as_raw_handle(), &mut mode) } == 0 {
        return Err(std::io::Error::last_os_error()).context("read fixture console mode");
    }
    Ok(mode)
}

fn set_input_mode(console: &std::fs::File, mode: u32) -> Result<()> {
    // SAFETY: the file owns this fixture process's attached console handle.
    if unsafe { SetConsoleMode(console.as_raw_handle(), mode) } == 0 {
        return Err(std::io::Error::last_os_error()).context("set fixture console mode");
    }
    Ok(())
}

fn assert_child_succeeded(output: Output) {
    assert!(
        output.status.success(),
        "console fixture failed: {}\n{}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn windows_browser_launcher_preserves_parent_input_mode() -> Result<()> {
    let executable = std::env::current_exe()?;
    assert!(executable.is_file(), "test executable must exist");
    let role = std::env::var(FIXTURE_ROLE).ok();
    if role.is_none() {
        // A hidden private console keeps this test away from the user's terminal.
        let temp = TempDir::new()?;
        let marker = temp.path().join("host-completed.txt");
        let output = Command::new(&executable)
            .args(["--exact", TEST_NAME, "--nocapture"])
            .env(FIXTURE_ROLE, "host")
            .env(FIXTURE_MARKER, &marker)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .output()
            .context("spawn private console fixture")?;
        assert_child_succeeded(output);
        // A stale exact test name runs zero tests successfully; require the host to finish.
        assert_eq!(std::fs::read_to_string(marker)?, "preserved");
        return Ok(());
    }

    let console = OpenOptions::new()
        .read(true)
        .write(true)
        .open("CONIN$")
        .context("open fixture console input")?;
    let initial = input_mode(&console)?;
    if matches!(role.as_deref(), Some("mutate" | "mutate-fail")) {
        set_input_mode(&console, initial & !INPUT_FLAGS)?;
        assert_eq!(input_mode(&console)? & INPUT_FLAGS, 0);
        std::fs::write(
            std::env::var_os(FIXTURE_MARKER).context("fixture marker")?,
            "mutated",
        )?;
        if role.as_deref() == Some("mutate-fail") {
            anyhow::bail!(EXPECTED_FAILURE);
        }
        return Ok(());
    }
    assert_eq!(role.as_deref(), Some("host"));

    let temp = TempDir::new()?;
    let marker = temp.path().join("mutated.txt");
    let plan = BrowserLaunchPlan {
        program: "cmd",
        args: vec![
            "/D".into(),
            "/C".into(),
            executable.to_string_lossy().into_owned(),
            "--exact".into(),
            TEST_NAME.into(),
            "--nocapture".into(),
        ],
    };
    for (isolated, fail) in [(false, false), (true, false), (true, true)] {
        let before = initial | INPUT_FLAGS;
        set_input_mode(&console, before)?;
        let mut command = plan.command();
        if !isolated {
            // Positive control: prove the fixture can corrupt a shared console.
            command.creation_flags(0);
        }
        let output = command
            .env(FIXTURE_ROLE, if fail { "mutate-fail" } else { "mutate" })
            .env(FIXTURE_MARKER, &marker)
            .stdin(Stdio::null())
            .output()
            .context("spawn browser-launch console fixture")?;
        if fail {
            assert!(
                !output.status.success(),
                "failing launcher unexpectedly succeeded"
            );
            let diagnostic = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            assert!(diagnostic.contains(EXPECTED_FAILURE), "{diagnostic}");
        } else {
            assert_child_succeeded(output);
        }
        assert_eq!(std::fs::read_to_string(&marker)?, "mutated");
        std::fs::remove_file(&marker)?;
        let after = input_mode(&console)?;
        set_input_mode(&console, initial)?;
        if isolated {
            assert_eq!(
                after, before,
                "browser launcher changed parent console input mode"
            );
        } else {
            assert_eq!(
                after,
                before & !INPUT_FLAGS,
                "positive control did not mutate parent"
            );
        }
    }
    std::fs::write(
        std::env::var_os(FIXTURE_MARKER).context("host completion marker")?,
        "preserved",
    )?;
    Ok(())
}
