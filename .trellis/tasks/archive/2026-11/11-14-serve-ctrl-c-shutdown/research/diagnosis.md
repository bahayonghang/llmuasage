# Research: Windows serve Ctrl+C and console inheritance

- Query: Why does default `llmusage serve` fail to stop from keyboard Ctrl+C while `serve --no-open` stops?
- Scope: internal source, read-only inspection of the reported live process, isolated Windows console experiments
- Date: 2026-11-14

## Findings

### Root-cause statement and confidence

The Windows browser launcher inherits the terminal console (`src/commands/serve.rs:320`), allowing its launcher/browser descendants to change the same console input mode used by `serve`; the reported live console had `ENABLE_PROCESSED_INPUT` disabled, so keyboard Ctrl+C could not generate the signal awaited at `src/commands/serve.rs:138`.

The precise descendant that changed the reported console is not identified. The console state is directly measured, the user supplies the same-terminal `--no-open` contrast, and an isolated deterministic fixture proves both the inheritance failure and the proposed isolation. Do not claim a captured before/after transition for the original browser executable.

### Source trace

- `src/commands/serve.rs:253-260`: opens the dashboard through a synchronous child-process `.status()` call; redirects stdin/stdout/stderr to null.
- `src/commands/serve.rs:306`: Windows launch plan is `cmd /C start "" <loopback-url>`.
- `src/commands/serve.rs:320-324`: constructs a command with ordinary console inheritance. Redirecting standard handles does not prevent `CONIN$` access to the shared console.
- `src/commands/serve.rs:138-166`: awaits Tokio Ctrl+C and calls owned server shutdown.
- `src/web/mod.rs:365-387`: owned shutdown already has a finite deadline.
- `src/web/mod.rs:490`: Axum graceful shutdown consumes the owned cancellation token.
- `src/main.rs:1-5`: process returns an ExitCode through the normal Tokio runtime rather than calling `process::exit`.
- Legacy-accounting warning is emitted by `repair_legacy_token_accounting`; it preserves history, does not read stdin, and is not a signal handler or a raw-mode path.
- Repository raw-mode calls are in `src/tui/mod.rs`; no serve raw-mode code was found.
- Read-only Command Processor registry inspection found a Conda initialization hook in HKCU AutoRun and no HKLM AutoRun. This identifies an environment hook that default `cmd /C` executes, but does not establish that Conda changed the console mode; the isolated fixture deliberately uses `/D` to exclude AutoRun from its mechanism proof.

### Reported live-process evidence (read only)

`inspect_console.py` attached a separate helper to the existing reported serve process, opened `CONIN$` for mode inspection, queried `GetConsoleMode`, closed the handle, and detached. It sent no events, input, mode writes, or termination requests to the user's console/process.

Observed input mode: `0x1f0`.

| Flag | Observation | Consequence |
| --- | --- | --- |
| ENABLE_PROCESSED_INPUT (`0x1`) | false | Keyboard Ctrl+C is input, not an OS console-control signal |
| ENABLE_LINE_INPUT (`0x2`) | false | Console input is in a raw-style mode |
| ENABLE_ECHO_INPUT (`0x4`) | false | Input echo is disabled |

There were no remaining immediate child processes under the reported `serve`. This weighs against a currently-stalled `cmd` wait. The parent process was PowerShell.

### Clean-console controls

`console_probe.py` creates a new hidden private console and isolated llmusage state, waits for the dashboard URL, measures its input mode, then sends a real `CTRL_C_EVENT` only to that private console.

| Existing binary / command | Console mode | Result |
| --- | --- | --- |
| `target/debug/llmusage.exe serve --port 0 --no-open` | `0x1f7` | One generated event; exit code 0; no forced cleanup |
| Installed 2.1.0 `llmusage.exe serve --port 0` | `0x1f7` | One generated event; exit code 0; no forced cleanup |

The clean default browser launch did not recreate the mode corruption in that private console. `GenerateConsoleCtrlEvent` bypasses keyboard input processing, so its success does not disprove the user's keyboard report. These controls show that the listener and registered signal path work when a console-control event reaches the process.

An initial controller used `SetConsoleCtrlHandler(NULL, TRUE)` and contaminated a subsequent child with inheritable signal-ignore state. Its apparent default-launch timeout is invalid evidence and was discarded. The retained controller uses a local callback handler and fresh controller runs.

### Deterministic failure and mitigation experiment

Run `python .trellis/tasks/archive/2026-11/11-14-serve-ctrl-c-shutdown/research/inherited_console_probe.py`.

This creates a hidden private console and launches `cmd /D /S /C <fixture>` with null standard handles, matching the console-ownership shape of the browser helper. The harmless fixture opens `CONIN$` and clears only the processed/line/echo bits. It never opens a browser or touches a user console.

| Launch creation flags | Parent mode before | Parent mode after | Child result |
| --- | --- | --- | --- |
| Default console inheritance | `0x1f7` | `0x1f0` | Successfully changed its attached console |
| `CREATE_NO_WINDOW` (`0x08000000`) | `0x1f7` | `0x1f7` | Successfully changed only its separate hidden console |

This demonstrates why null standard handles are insufficient and why a Windows launcher creation flag is the smallest relevant fix. A global `SetConsoleMode` reset would act on user-owned terminal state and would be more invasive.

### Proposed implementation / regression guard

1. In the Windows `BrowserLaunchPlan::command` construction, use `std::os::windows::process::CommandExt::creation_flags(CREATE_NO_WINDOW)` so `cmd` and launched descendants do not share the serving terminal's console.
2. Keep macOS/Unix launch plans, browser policy, sync/data behavior, and server supervision unchanged.
3. Add a Windows native subprocess regression using a private console and a child fixture that clears the input flags. Exercise the actual command construction. Assert a successful fixture execution and unchanged parent console mode with the fixed launcher. Run red on the original launcher, green after the flag.
4. Keep the existing serve lifecycle tests. Validate process exit and port release in an isolated native console after Ctrl+C; generated CTRL_C alone does not validate keyboard-mode preservation.
5. Preserve external browser launch failure warnings. Do not add stdin readers: serve has no stdin-driven exit contract.

### Ctrl+D

`serve` does not read stdin. Ctrl+D represents EOF in common Unix terminal conventions, not an OS interrupt signal and not a general Windows service-stop shortcut. Its lack of effect is consistent with current design; this task should make Ctrl+C reliable rather than invent EOF shutdown behavior.

### Sibling sweep

- `src/commands/serve.rs`: one browser command builder; affected and in scope.
- `src/commands/codex_tracer/server.rs:368-390`: separate three-platform browser opener also uses Windows `cmd /C start` with null handles and synchronous `.status()`. It has the same console-inheritance risk on Windows, but belongs to a separate command/lifecycle. Report it for follow-up; do not silently expand this fix without parent scope review.
- No existing `CREATE_NO_WINDOW`/`creation_flags` launcher helper was found in `src/`.
- Tokio Web `spawn_blocking` query work exists and can affect runtime-drain behavior, but no evidence ties it to this reported browser-only keyboard failure. No async runtime rewrite is justified here.

## Related Specs / Files

- `.trellis/spec/llmusage/backend/web-server-contracts.md`: Ctrl+C ownership, bounded server shutdown, browser policy.
- `.trellis/spec/llmusage/backend/ci-toolchain-contracts.md`: platform-real subprocess tests and Rust gate.
- `docs/adr/0005-job-registry-in-memory.md`: cancellation/job ownership; no change needed.
- `research/console_probe.py`: generated-event clean-console control; creates disposable runtime state under research when run.
- `research/inspect_console.py`: read-only input-mode probe; never sends input/signals.
- `research/inherited_console_probe.py`: deterministic private-console inheritance experiment; writes small result markers under research.

## External References

No external web material was used for the diagnosis. API behavior above was observed directly on the current Windows host; constants are Windows console/process API values. The local Tokio 1.53.1 source confirms the Windows signal listener uses `SetConsoleCtrlHandler`.

## Caveats / Not Found

- The exact browser descendant or environment action that first cleared the reported terminal flags was not captured.
- Clean isolated default launch did not reproduce that external descendant's mutation; the deterministic fixture reproduces the console-inheritance capability and resulting flags.
- Browser GUI rendering is unrelated to this acceptance target. No user usage database was read or changed.
- Automatic approval review rejected both contained recursive cleanup and a narrower exact-path generated-binary cleanup, stating only `blocked by policy`. Generated state directories, result markers, and obsolete fake-launcher binaries therefore remain local under research. A local research `.gitignore` excludes them from version control. Do not force-stage them.
