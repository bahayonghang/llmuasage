# Native Windows acceptance — 2026-11-14

## Environment and isolation

Windows PowerShell launched through the execution tool's real PTY (`tty: true`).
Each serve invocation uses an isolated temporary `LLMUSAGE_HOME`, pricing refresh disabled,
and port 0. No usage history or console input of the user's live serve is changed.
Ctrl+C is sent as input byte `\x03` to the PTY; this exercises terminal input processing,
unlike a direct `GenerateConsoleCtrlEvent` call.

## Baseline control: installed 2.1.0, `serve --no-open --port 0`

- Dashboard URL was printed at `127.0.0.1:7979`.
- `GET /api/health` returned 200.
- An independent SQLite read found `('serve', 'running')` before interruption.
- Sent one `\x03` through PTY stdin.
- The PTY ended; an independent read found `('serve', 'success', 'listen=127.0.0.1:7979')`.
- An independent socket successfully rebound the original address/port.
- The PowerShell wrapper reported interrupt status 1. That is not asserted as the child's
  application exit code; the successful serve run-log and released port establish graceful
  completion. Separate isolated-console probes measure the child exit code directly.

## Fixed default launch

Executable: freshly built `target/debug/llmusage.exe`, normal default-feature build.
Command: `llmusage --home <isolated-temp-root> serve --port 0`, without `--no-open`.

- Dashboard URL was printed at `127.0.0.1:13917`; automatic browser launch remained enabled.
- `GET /api/health` returned 200.
- An independent SQLite read found `('serve', 'running')` before interruption.
- Read-only `inspect_console.py` inspection of this isolated child confirmed mode `0x1f7`:
  processed, line and echo input all true after browser launch.
- Sent one `\x03` through PTY stdin. The session ended immediately (tool response <1 ms).
- An independent SQLite read found `('serve', 'success', 'listen=127.0.0.1:13917')`.
- An independent socket successfully rebound `127.0.0.1:13917`.
- As with the baseline, the PowerShell wrapper reported interrupt status 1; it is not
  asserted as the application's exit code. Run-log success and port release independently
  demonstrate graceful serve shutdown.

Result: keyboard shutdown, live HTTP, tracked lifecycle and port reuse all passed in a real
Windows pseudoterminal. The mutating native regression separately passed after its
pre-fix failure; see `implementation.md` for exact red/green commands and assertion.

## Limits

The installed binary's clean default browser launch did not reproduce the user's original
external mode change. The regression fixture must therefore also prove the specific shared
console failure (red) and isolation (green), rather than relying only on a clean end-to-end run.
