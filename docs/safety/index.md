# Safety

`llmusage` is designed around a local-first boundary. This page lists the data paths and the commands that can write or delete local state.

## Local data paths

Default runtime root:

```text
~/.llmusage/
```

Common files and directories:

| Path | Purpose |
| --- | --- |
| `~/.llmusage/llmusage.db` | SQLite database for usage, buckets, cursors, diagnostics, jobs, run logs, and metadata |
| `~/.llmusage/desktop.json` | Windows app language, theme and system-follow preference, window material, font family, text size, app scale, density, applied filters, statistics refresh interval, sync schedule and its SSH and price permissions |
| `~/.llmusage/cache/subscription-usage.json` | Local quota cache shared by the terminal and Windows app |
| `~/.llmusage/backups/` | Historical integration backups plus database/pricing recovery material |
| `~/.llmusage/exports/` | Static HTML exports |
| `~/.llmusage/logs/llmusage.ndjson.*` | Local structured runtime diagnostics and command tracing |
| `~/.llmusage/pricing/` | Content-addressed local base, overlay, and effective pricing catalogs |

CLI runtime root precedence: `--home <PATH>` > `LLMUSAGE_HOME` > `~/.llmusage`. The [Windows app](../guide/install-and-init#windows-desktop) uses `LLMUSAGE_HOME` or the default. Keep this directory when changing desktop versions.

Current releases do not install hooks or plugins. After upgrading a machine that used a hook-enabled release, run `llmusage uninstall` once to remove only llmusage-owned legacy configuration entries, wrappers, and atomic-write residue. Historical `*.bak` files and usage data remain; `uninstall --purge` is the explicit command that removes the runtime root.

## What is not uploaded

`llmusage` does not create an account session, device token, or upload queue. It does not upload usage events. Report, dashboard, and export surfaces read local SQLite.

[Scheduled imports](../reference/sync-policy#schedule-imports-on-windows) are off by default. Enabling the timer does not grant permission to contact SSH hosts or fetch public prices. Each permission is separate. Turning off the schedule clears both.

Opening **Usage** in `llmusage dash` or **Quota** on Windows checks the [shared quota policy](../reference/sync-policy#quota) before checking credentials or displaying cached readings. Disabled providers stay off during manual refresh. The cache defaults to 5 minutes and may contain private account details. Keep it out of shared logs and backups intended for publication. On a cache miss, or when you manually refresh that page, llmusage can query Claude, Codex, Grok Build or Kimi using existing local credentials. These read-only requests do not refresh tokens, rewrite credential files or upload usage. Neither automatic statistics refresh nor scheduled imports poll quota. A manual sync can separately refresh public prices from LiteLLM and models.dev and pull from enabled SSH hosts.

Optional SSH remote import is a user-triggered pull from a host you register with `llmusage remote add`. The local process runs `ssh` and reads normalized shard fields from stdout. Prompt text and raw session JSON are not sent. The remote binary parses artifacts on that machine; the local database is the only write target.

Project labels are derived locally. Sensitive path dimensions are stored as hashes where the schema needs stable grouping.

Runtime diagnostics stay local. `LLMUSAGE_LOG` controls the NDJSON log files (`off`, `error`, `warn`, `info`, `debug`, or `trace`; default `warn`), while `RUST_LOG` controls console stderr. Files rotate at 10 MiB during a running process and retain at most 30 MiB, seven files, and seven days. The local `logs`/`diagnostics` status reports retained bytes and files, queue-dropped events, and rotation/retention failures. Runtime log events include command labels, run ids, sources, module targets, and error summaries; they do not intentionally record prompts, responses, or raw source JSON. Paths may appear in human error summaries, so treat diagnostics bundles as local troubleshooting artifacts.

Use `llmusage logs --limit 50 --level warn` to query recent runtime log entries across retained shards and SQLite `run_log` records. The command reads only local files/database rows and does not upload anything. Rotation and retention run continuously while the process writes logs; a restart is not required.

## Normal sync is retention-safe

```powershell
llmusage sync
```

Normal sync imports new/changed local source artifacts. If a file-backed source that was previously imported is now missing, sync keeps imported usage history and marks the source file as missing for diagnostics.

The Web and TUI sync command center treats this missing-file/rebuild protection
as a neutral fact, not as an ordinary sync failure. Its headline reflects lock
contention, the latest failed usage import, an empty state, or readiness; the
source and protected-event counts remain visible in sync details. A completed
foreground sync writes a `run_log` row before releasing the worker lock, so the
latest command and `finished_at` update with the same run shown by the panel.

## Normal sync preserves legacy accounting

Ordinary `llmusage sync` detects selected parser sources that still use an older token-accounting contract. By default, it preserves that source's existing history, cursors, and accounting marker, skips that source's writes for the round, and warns that explicit repair is required (`llmusage sync --rebuild --source <source>`). Other current sources in the same run still sync.

The sole exception is a run where stdin, stdout, and stderr are all terminals, with no `--recent-days` and no `--json-events`: when read-only coverage detects recoverable loss for `antigravity` or `antigravity_ide`, users can explicitly accept data loss for that product to rebuild it in the same run. All other legacy sources remain skipped. Ordinary sync with `--recent-days` never prompts or rebuilds because a bounded run must not reset full history.

## Rebuild can be destructive

```powershell
llmusage sync --rebuild
```

`--rebuild` resets parser-backed usage state source by source before reparsing local sources. A rebuild that would delete unattributed hook-era Antigravity rows is refused even with `--allow-lossy-rebuild`. If imported file-backed history for a parser source depends on files that are now missing, llmusage refuses the rebuild before any reset.

The explicit override is:

```powershell
llmusage sync --rebuild --allow-lossy-rebuild
```

Use it only when you accept clearing unrebuildable imported history.

## Dashboard startup preserves legacy history

`llmusage serve` checks for legacy parser-backed token accounting before it binds a local port. It preserves existing data and displays the accounting warning; it does not rebuild legacy sources. The dashboard continues to start and existing history remains readable, while normal writes remain guarded until explicit repair.

`llmusage serve` never enables `--allow-lossy-rebuild`. Parserless sources are not migration targets.

## Diagnose missing source files

```powershell
llmusage diagnostics --out .\llmusage-diagnostics.json
```

Diagnostics include source-file archive state such as missing file count, protected event count, and lossy rebuild risk.

If a source file should be intentionally ignored, use the explicit write path:

```powershell
llmusage diagnostics --forget-file <PATH> --source codex
```

This marks the row as `deleted_by_user` and removes its cursor row.

## Pricing catalog changes are local-file only

```powershell
llmusage catalog apply .\pricing-overlay.json
llmusage catalog status --json
llmusage catalog reset
llmusage doctor --refresh-pricing .\litellm-prices.json
```

`catalog apply` activates an incremental v2 overlay. `doctor --refresh-pricing` activates a complete base snapshot and clears any overlay. Both manual catalog commands accept only existing local files; URLs and remote fetching are refused. Default `sync` separately refreshes the public LiteLLM and models.dev price tables and does not upload usage.

Activation writes SHA-256-addressed files under `~/.llmusage/pricing/`, recomputes local event and bucket costs, and then switches SQLite catalog metadata. A missing, modified, or invalid selected file is an explicit error; llmusage does not silently fall back to embedded prices. `catalog reset` removes an overlay and recomputes costs with its recorded base. Unreferenced digest files may remain as local audit artifacts and are removed by `uninstall --purge` with the rest of the runtime root.

## Browser dashboard boundary

`llmusage serve` binds to `127.0.0.1` by default. Its loopback router contains the full local dashboard, including projects, logs, diagnostics, cursor health, job reads, behavior analytics, Usage analysis, and guarded write routes.

`llmusage serve --public` explicitly binds `0.0.0.0` and selects a separate read-only router. Only the browser shell/assets, a field-allowlisted aggregate `/api/dashboard` projection, and a fixed minimal `/api/health` response are mounted. Raw logs, diagnostics, local path/project fields, internal errors, job state, and all mutation routes are absent rather than protected by `Host` or `Origin` headers. Remote diagnostics would require a future explicit opt-in with authentication.

The reduced public view still has no authentication or TLS and reveals aggregate usage, model, and source data. Do not expose it directly to an untrusted network; use a firewall or authenticated reverse proxy. Prefer the loopback listener through an SSH tunnel when full dashboard capabilities are required remotely.

## Static export boundary

`llmusage export html` writes a static snapshot directory. `snapshot.json` includes aggregate tables such as `projects`, `hosts`, models, and sources, plus any `recent_failures` error strings captured at export time. Share the directory only if you accept those project labels, hosts, usage totals, and failure strings.

Local diagnostics include the runtime directory (`archive_root`). The local `/api/health` and full `/api/dashboard` responses also include cursor keys (`cursor_key`), which can contain full source file paths. HTML exports omit both fields from `snapshot.json`. Older bundles may still contain cursor keys. Export a fresh copy before sharing.
