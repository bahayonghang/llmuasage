# Implementation receipt: Windows browser console isolation

## Change

- `src/commands/serve.rs`: Windows `BrowserLaunchPlan::command` sets `CREATE_NO_WINDOW` (`0x08000000`). The browser launcher gets a separate hidden console, preserving the serve terminal's input mode. Existing arguments, stdio redirection, exit-status warning handling and supervisor remain intact.
- `src/commands/serve/windows_tests.rs`: a Windows-only native test self-spawns into a private hidden-console host, then launches a mutator through the actual command builder. The mutator opens `CONIN$`, clears processed/line/echo input and records successful execution. An explicit unisolated positive control must change the parent mode; the production command must preserve it.
- Both READMEs and both Dashboard pages document Ctrl+C, `--no-open` and the absence of stdin/EOF shutdown. Dashboard pages describe the Windows console boundary.
- No dependency, lockfile, source-accounting, database, Web listener or Tokio runtime changes.

## Red / green evidence

The regression was added before the production change. No shared-worktree revert or stash was used.

Red command:

```powershell
cargo test --locked --all-features --lib commands::serve::windows_tests::windows_browser_launcher_preserves_parent_input_mode -- --exact --test-threads=1 --nocapture
```

Result: exit 1, 0 passed / 1 failed. The child mutator and positive control succeeded, then the production builder assertion failed: actual parent mode `496` (`0x1f0`) versus expected `503` (`0x1f7`). This is the intended input-mode assertion, not a spawn/setup failure. Local full output: `C:/Users/lyh/AppData/Local/rtk/tee/1794654048_cargo_test.log`.

After adding the Windows creation flag:

```powershell
cargo test --locked --all-features --lib commands::serve:: -- --test-threads=1
cargo fmt --check
```

Result: all 12 serve tests passed, 0 failed; format check passed. These include the native regression, platform launch arguments, browser policy, localized signal failures, tracked lifecycle and server errors. The Windows linker emitted its library/export creation banner as a `linker_messages` warning; no warning was suppressed.

## Coordinated verification (completed)

- `cargo build --locked --bin llmusage` passed and refreshed `target/debug/llmusage.exe` for main-session native PTY acceptance. It emitted the same Windows linker banner warning. `git diff --check` also passed.
- Main-session default-launch keyboard Ctrl+C / HTTP / port release / run-log acceptance passed; see `native-acceptance.md`.
- Independent `just ci` passed. The final test-only failed-child case then passed focused native / fmt / clippy checks. Full counts and the source-reviewed warning-branch limitation are recorded in `check.md`.
- The precise original browser descendant that changed the reported live console remains unidentified. The fix closes the measured console-sharing boundary rather than attributing it to a named browser.
- The analogous `codex-tracer` browser helper remains an unmodified sibling risk, as scoped by the approved plan.

No commits or external publishing were performed by this implementer.
