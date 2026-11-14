# Design: Windows browser launcher console isolation

## Boundary and evidence

`serve_session` owns the Web server and launches the browser through `BrowserLaunchPlan::command`. Windows currently uses `cmd /C start "" <loopback URL>`, inheriting the foreground console even though stdin/stdout/stderr are redirected. A launched process can still open `CONIN$` and change the shared input mode.

The user confirmed `--no-open` restores Ctrl+C behavior. Read-only inspection of the reported live process found processed input disabled (`0x1f0`), explaining why physical Ctrl+C is not delivered to Tokio. Direct GenerateConsoleCtrlEvent probes bypass that mode and are not acceptance for the keyboard path. Exact browser-side mutation remains to be isolated; do not claim a synchronous launch wait was proven.

## Minimal change

On Windows only, create the browser launcher with `CREATE_NO_WINDOW` through `std::os::windows::process::CommandExt`. It must have no access to the parent console. Preserve existing program/arguments, exit-status warning handling, browser policy, supervisor, public API, database state and all non-Windows behavior.

Prefer isolating the process over resetting the terminal to a hard-coded cooked mode, which could overwrite legitimate caller settings. No new Tokio process feature or asynchronous launcher lifecycle is needed for the observed input-mode defect.

## Regression evidence

Use a fresh hidden console for a control fixture and launch a helper through the actual command-construction boundary. The helper tries to open the attached console and clear processed input. Demonstrate the unisolated positive control can alter mode, then verify the production launcher cannot access or mutate the parent console. Test the keyboard Ctrl+C route separately from directly injected control events.

## Compatibility and rollback

No flags, output payloads, schema, source accounting or dependency versions change. Automatic browser launch still occurs and failures remain warnings. Rollback is confined to the Windows command creation option and its regression guard. A synchronous browser helper that hangs is a separate potential limitation unless evidence establishes it in this case.
