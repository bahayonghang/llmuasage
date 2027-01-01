# llmusage

[简体中文](./README.zh-CN.md) · [Docs](https://bahayonghang.github.io/llmuasage/)

> **Naming note:** the crate and binary are `llmusage`; the GitHub repository is `llmuasage` (extra `a`). Links to the hosted docs use the repo spelling.

Local-first usage analytics for AI coding CLIs. `llmusage` passively reads local Codex, Claude Code, OpenCode, Kimi Code, Pi, Oh My Pi, Grok Build, ZCode, Antigravity CLI, IDE and App, and DeepSeek Harness artifacts into SQLite. Reports, terminal and browser dashboards, the [Windows desktop app](#desktop-app) and offline HTML exports use that database without uploading usage. The `dash` Usage tab and desktop Quota page can query providers with existing CLI credentials.

> Current crate version: `2.3.0`.

![llmusage web dashboard overview](./docs/public/screenshots/web-dashboard-overview.png)

<small>The local dashboard shows 2,201 tokens across 96 synthetic requests from April 1–4, 2026 (UTC).</small>

## Install

```powershell
cargo install llmusage --git https://github.com/bahayonghang/llmuasage.git
```

For development, use `just install` from this checkout, or `cargo run` to run directly:

```powershell
just install
cargo run -- --help
```

Update an installed copy from the official repository with Cargo:

```powershell
llmusage update --check
llmusage update
llmusage update dev
```

`update` requires Git, Rust, and Cargo. The default `main` channel resolves the
highest stable release tag from the official repository, displays its tag and
commit, and installs that immutable commit with Cargo's `--rev`. The command
resolves the target again after confirmation and refuses to continue if it
changed. `llmusage update dev` displays the current commit but intentionally
follows the mutable `dev` branch and is not a verified stable release.
`--check` / `-c` contacts the official repository to resolve refs and prints the
plan, but never starts Cargo.

The CLI defaults to Simplified Chinese when a profile has no language preference. Open `llmusage setting` to choose with the arrow keys, or run `llmusage setting language en` for English. The saved choice survives upgrades. You can also use `llmusage lang en|zh|zh-CN` before or after `init`. Help, argument errors, human results, console logs, and new `dash`/`tui` sessions follow that setting. Add `--zh` to any help invocation (`llmusage --help --zh`, `llmusage -h --zh`, `llmusage help --zh`, or `llmusage <COMMAND> --help --zh`) to select Chinese for that help invocation only. See the [language reference](./docs/reference/cli.md#interface-language).

The runtime lives under `~/.llmusage/` by default, with precedence `--home <PATH>` > `LLMUSAGE_HOME` > default. Language preferences are saved in that root's `cli-settings.json`, so profiles are independent. `clean` uses explicit `--home` or the default root and ignores `LLMUSAGE_HOME`.
Structured runtime logs are local-only NDJSON shards at `~/.llmusage/logs/llmusage.ndjson.*`. Control file logging with `LLMUSAGE_LOG=off|error|warn|info|debug|trace` (default: `warn`); `RUST_LOG` continues to control console stderr logging. Shards rotate at 10 MiB while the process is running and retain at most 30 MiB, seven files, and seven days.

## Fast path

```powershell
llmusage setting language en
llmusage init
llmusage sync
llmusage
llmusage serve
```

What this does:

1. `init` creates `~/.llmusage/` and bootstraps `llmusage.db`; it does not modify third-party tool configuration.
2. `sync` passively parses local sources incrementally and writes usage rows, 30-minute buckets, source-file diagnostics, and behavior facts. After the local driver it also pulls enabled registered SSH remotes. Ordinary sync keeps legacy token-accounting history, skips that source's writes, and warns that repair is explicit `llmusage sync --rebuild --source <source>`. When stdin, stdout, and stderr are all terminals, with no `--json-events`, `--rebuild`, or effective day limit (including saved settings), it asks before rebuilding `antigravity` or `antigravity_ide`.
3. `llmusage` shows the default daily report for the last 7 calendar days.
4. `serve` keeps existing usage plus any token-accounting warning and starts the dashboard on `127.0.0.1` by default. It does not implicit-rebuild. Use `serve --public` only when you intentionally need remote access: it exposes an unauthenticated, non-TLS aggregate dashboard, but keeps project labels, logs, diagnostics, job state, and all write routes local-only.

Stop `serve` with Ctrl+C. Use `serve --no-open` to open the printed URL yourself. Ctrl+D does not stop the server; `serve` does not read stdin.

On the first sync after an embedded pricing catalog upgrade, `sync` reprices historical events before scanning sources. Stderr reports the catalog versions, processed/total events, bucket reconciliation, and completion. `sync --json-events` exposes the same pricing lifecycle as NDJSON-only stdout.

OpenCode sync supports both the legacy SQLite tables and OpenCode v2 `session_message` records. It imports completed assistant usage and inline tools; a later sync picks up messages that finish after the current run. Console WARN tags are yellow and ERROR tags red on a terminal. Set `NO_COLOR` or `LLMUSAGE_NO_COLOR` to disable these colors; redirected output and structured log files contain no ANSI styling.

Select parsers and check paths in **Settings → Data & Sync → Local sync sources** on Windows. The next ordinary CLI, desktop, terminal or local browser sync uses `sync-policy.json` from the same runtime directory. In **Settings → Data & Sync → Sync window and concurrency**, save recent days and concurrency. Leave both blank for all history and automatic concurrency. Review sources, the UTC window, SSH hosts and possible online price updates before choosing **Start sync**. If a confirmed directory changes, check the path and confirm again. Records already imported are kept. Turning off every local parser stops local scans and preserves history. Report filters do not affect imports. `--source` and supported path variables override only their own fields for that run. Older clients ignore this file. Upgrade before relying on it. See [shared sync settings](./docs/reference/sync-policy.md).

## Supported local sources

| Source        | Local artifacts / status                                                                                                                                            |
| ------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Codex         | OpenAI Codex rollout/session JSONL                                                                                                                                    |
| Claude        | Claude Code project JSONL                                                                                                                                             |
| OpenCode      | OpenCode local SQLite usage database                                                                                                                                  |
| Antigravity CLI / IDE | `~/.gemini/antigravity-cli/conversations/*.db` / `~/.gemini/antigravity-ide/conversations/*.db` (`GEMINI_CLI_HOME` overrides the `.gemini` root); separate `antigravity` / `antigravity_ide` passive SQLite sources, with hook history retained |
| Antigravity App | The `antigravity_app` source reads verified usage from `~/.gemini/antigravity/conversations/*.db`. Copies with matching native request identities count once. |
| Kimi Code     | `~/.kimi-code/sessions/**/wire.jsonl` (or `KIMI_CODE_HOME`), turn-scoped `usage.record` rows only                                                                    |
| Pi            | `~/.pi/agent/sessions/**/*.jsonl` (or `PI_AGENT_DIR`) as source `pi`                                                                                                |
| Oh My Pi      | `~/.omp/agent/sessions/**/*.jsonl` as source `omp`. Overlapping paths belong to `pi`. Ordinary `sync` keeps legacy `pi` rows and skips `pi` writes; repair with `sync --rebuild --source pi` for Pi files only. If the legacy ledger includes OMP files, review all sources before a full `sync --rebuild`. Later provider/project/cost/behavior backfill uses `sync --rebuild --source omp`. |
| Cindy         | Official `{config}/Cindy/pi-agent-home/sessions` and `{config}/CindyGlobal/pi-agent-home/sessions` as source `cindy`. `config` is `%APPDATA%`, `~/Library/Application Support`, or `$XDG_CONFIG_HOME`/`~/.config`. `LLMUSAGE_CINDY_SESSION_DIRS` replaces those roots. Overlaps with Pi or Oh My Pi stay with those sources. `sessions/shared` is not imported. |
| Grok Build    | `~/.grok/sessions/*/*/` (or `GROK_HOME`), reading only the session-root `updates.jsonl`, `signals.json`, `summary.json`, `events.jsonl`, and `usage.json` sidecars       |
| ZCode         | `~/.zcode/cli/db/db.sqlite` (or `ZCODE_HOME`) `model_usage` completed rows                                                                                           |
| DeepSeek Harness | `~/.dsh/sessions/**/session.jsonl.zstd` or `session.jsonl` (or `DSH_HOME`); zstd frames dispatched by magic bytes                                                 |

Kimi Code, Pi, Oh My Pi, Cindy, ZCode, Antigravity CLI, DeepSeek Harness, and Grok Build are passive, precise sources: they keep raw model names, use source-scoped cursors for incremental/idempotent replay, and never persist transcript text. Pi and Oh My Pi share one parse implementation and keep separate cursors. Pi support is verified with local Oh My Pi samples plus sanitized Pi-compatible fixtures; Pi-only local evidence is still limited. Grok Build reads the numbered `usage.json` ledger verified with version 1.0.45 or completed usage events in older sessions. Conflicting snapshots preserve prior usage. Older sessions with only context counters retain their total-only approximation. The 2.x on-disk usage format awaits a versioned sample. Cost stays `unpriced` because the catalog has no grok row, and `costUsdTicks` is not used. `source-status` and `dash` also show monitor-only platform candidates such as Reasonix, Gemini CLI, Cursor, Copilot, Zed, Kiro, Goose, Kimi shell/Qwen, Roo/Kilo/Cline, Codebuff, Crush, Warp/Oz, Amp, Hermes, and Trae. Monitor-only means llmusage can probe candidate local roots and explain why parsing is blocked; it does not write zero usage rows or untrusted token rows.

Machines upgraded from a release that installed hooks or plugins should run `llmusage uninstall` once. The command removes only legacy llmusage-owned entries and wrappers while preserving historical backups and usage data; `--purge` additionally removes the runtime root.

## Common commands

```powershell
llmusage setting
llmusage setting language en
llmusage setting language zh
llmusage daily --source codex --since 20260501 --until 20260518
llmusage weekly --sections daily,monthly --no-cost
llmusage codex daily --since 2026-05-01 --until 2026-05-18
llmusage monthly --breakdown
llmusage session --project my-repo
llmusage blocks --active
llmusage source-status
llmusage remote add devbox user@devbox
llmusage --help --zh
llmusage help --zh
llmusage dash
llmusage codex-tracer
llmusage logs --limit 50 --level warn
llmusage catalog status
llmusage update --check
llmusage export html --out .\llmusage-report
```

Report commands are read-only SQLite queries; run `llmusage sync` when the database is stale.

In Windows **Settings → Data & Sync → SSH hosts**, test a destination, then save it to enable imports. `llmusage remote list` shows the shared selection. Both `sync` and `remote sync` skip disabled hosts. `remote sync --host devbox` opts in for one run. Removing a registration keeps its usage history. Registering it again starts with a new identity and an empty watermark. Choose another label to keep a different destination’s data separate.

## Reports

`daily`, `weekly`, `monthly`, and `session` use the shared coding-agent report shape. Daily, weekly, and monthly human tables show aggregate and per-source rows, with labels following the selected language; session shows source rows. CLI JSON uses camelCase fields, and `--by-agent` adds the nested source rows to JSON. `weekly` groups by the Monday that starts each week. `--locale` retains its report compatibility values; it does not select interface language or change number formatting.

Report date filters accept either `YYYYMMDD` or `YYYY-MM-DD`. Use `--sections daily,weekly,monthly,session` to combine periods in one output (the requested command period stays first), and `--no-cost` to remove cost columns and JSON cost fields without changing token totals.

For a single-source view, use `llmusage <source> <period>`, for example `llmusage claude daily` or `llmusage codex monthly`. The supported source hosts are `claude`, `codex`, `opencode`, `antigravity`, and `antigravity-ide`; each supports `daily`, `weekly`, `monthly`, and `session`. They return the same data as `<period> --source <source>`, but remove the Agent comparison layer from text and JSON. `blocks` intentionally remains a top-level command. This uniform source surface is an llmusage extension, not a claim that every source mirrors ccusage's per-source capability matrix.

`llmusage dash` uses a tokscale-style terminal dashboard and reads the same profile's language once at startup. Reopen it after changing `lang`; there is no live language menu. Keyboard controls: `tab`/`shift-tab` or `1`-`9` switch views; `j`/`k`, arrows, Page Up/Page Down, Home/End, or the mouse wheel select rows; `o` cycles sortable columns and `O` reverses direction; `s` opens the source picker; `r` refreshes dashboard data and, in Usage, quota with the cache bypassed; `R` toggles data auto-refresh without polling quota APIs; `m` toggles hidden Usage emails; `y` opens Source Sync / Platform Monitor; `x` runs sync with shared settings; `?` opens help/settings; and `q` exits. See [dash controls](./docs/reference/cli.md#llmusage-dash).

Browser and desktop dashboard language and exported HTML remain independent. JSON/NDJSON/SSH/HTTP data, stored diagnostics and historical/file logs keep their canonical values; human console and supported log replay text follow `lang`, while third-party or unknown historical details may remain in their original language. Statusline labels follow `lang` with separate language caches.

The browser dashboard includes behavior panels and a local usage-analysis workbench for time, metric, and group-by analysis, including tool/non-tool cost attribution and offline snapshot export.

## Desktop app

The native GPUI app shares the CLI's `llmusage.db`. It opens **Overview** without starting `llmusage serve`, binding a dashboard port or loading WebView2. **Usage records** and **Sessions** keep your filters. In **Sessions**, rank the top ten by tokens, cost or active minutes. Open **Recent sessions** to find any matching session. Select a row to see its records and press `Esc` to return to that row.

In **Overview**, check **Total tokens**, the scope and price coverage before reading the trend. Use the arrow keys to inspect periods. Press `Tab` to focus a ranked source or model, then use the left and right arrows to read its full name. Press `Enter` to filter on a selectable row. **Refresh** advances the **Last 24 h** cutoff. Automatic updates keep it fixed.

Open **Usage analysis** to compare a ranking with its time series. Choose **Sessions** to count distinct sessions across the full range. One session can appear under several models. **Page filters** apply only to this analysis.

In **Behavior analysis**, switch between Activity, Tools, Suggestions and Compare. Each section shows its evidence status. Retry a failed section while keeping other results from the same report version.

Use the top-left navigation button to keep a compact icon rail. Hover over an icon or tab to it to see its name beside the app title. The footer shows the same sync state as **Status**. Use **Sync** below it to start a job or cancel one from any report. In **Status**, check **Diagnostics** for missing files and open **Cost details** to see how many records have a known price. In **Usage records**, press `Enter` on a row for the full time, model, session, project and exact known cost. Press `Esc` to return to that row.

Select a period, ranked model or active date in **Usage records** to inspect its events. Use **Undo drill-down** or `Esc` to go back one step. **Export CSV** on Overview, Usage records and Sessions previews the full applied scope and its price coverage. Choose **Save As…** to save all six sections. A drill-down leaves the exported range unchanged.

Press `Ctrl+F` on a report to open **Filters**. Search by model, source, host or project name or ID. Press `↓` to enter the list, `End` to reach the last match and `Enter` to update the draft. Choose **Apply** to change the report. Press `Esc` to back out one level at a time and discard unapplied changes.

Open **Settings** at the bottom of the sidebar or press `Ctrl+,`. Search in English or Chinese to change the app language, theme, window material or statistics refresh interval. Under **Appearance & Typography**, preview a local font and adjust text size, app scale and density independently. Use `Esc` to return to your report.

In **Settings → Data & Sync → Scheduled sync**, choose 15, 30 or 60 minutes to import while the window is open. The schedule is off by default. It reads local sources only unless you separately allow SSH or online price updates. Check the next run and last result here. Statistics refresh never starts an import.

Only opening **Quota** or refreshing it can query providers. In **Settings → General → Quota providers and cache**, choose providers and a cache lifetime shared with `llmusage dash` in the same profile (default 5 minutes). Disabled providers are skipped even on refresh. Both clients recheck permissions before showing results or revealing an address. The terminal rechecks delayed results before accepting them. For readings already on screen, both clients apply external edits at the next policy check. The page hides email addresses by default and shows reset times with known offsets in UTC. **Refresh** bypasses the cache. Statistics auto-refresh does not poll providers. A manual sync can refresh public prices and pull from enabled SSH hosts.

From the repository root on Windows x64, use `just`, Rust 1.100.1 (MSVC), the C++ build tools and Windows SDK. Packaging also needs Python 3.11+ and NSIS 3.11. No desktop npm setup is required.

| Command | Result |
| --- | --- |
| `just desktop-dev` or `just tdev` | Run the native app without installing it |
| `just desktop-check` or `just desktop-test` | Check formatting, run Clippy and tests |
| `just desktop-build` | Build Release and write the unsigned installer under `desktop/native/target/release/bundle/nsis/` without running it |
| `just tinstall` | Build and run that exact installer |

SmartScreen may warn or block installation. The targets are Windows 10 22H2 x64 and Windows 11 x64. [Core checks](./docs/reports/spec-77/candidate.md) covered the extracted client on Windows 11 x64 only, not system installation or upgrade. Keep the previous installer and the same data directory for rollback. See [Windows setup and rollback](./docs/guide/install-and-init.md#windows-desktop) and the [dashboard guide](./docs/dashboard/index.md#desktop-app).

## Pricing catalog

Model pricing and context windows default to the embedded `static-v3` catalog. `llmusage sync` automatically refreshes public price tables from LiteLLM and models.dev without uploading usage, caching them locally with a 1-hour TTL. It includes `gpt-6-astra` for Codex and OpenCode, `claude-fable-5-1` and `claude-mythos-5-1` for Claude and OpenCode, and `gpt-5.6-luna`, `gpt-5.6-terra`, and `gpt-5.6-sol` for Codex and OpenCode, including the exact `gpt-5.6` alias for Sol. Astra and GPT-5.6 use request-scoped long-context pricing above 272,000 prompt tokens.

Apply a local incremental overlay without copying the embedded catalog:

```powershell
llmusage catalog apply .\pricing-overlay.json
llmusage catalog status --json
llmusage catalog reset
```

An overlay adds, replaces, or removes complete model definitions by stable model id. Applying or resetting a catalog recomputes persisted event costs and 30-minute bucket pricing. `doctor --refresh-pricing <PATH>` remains the compatibility entrypoint for a complete base snapshot, not an overlay. `llmusage sync` automatically refreshes the two public price tables (LiteLLM and models.dev); usage is never uploaded, and if a source cannot be refreshed, the last good cache or the embedded catalog is used. Catalog apply/reset commands remain local files.

During repricing, the terminal shows the processed count, total and percentage, then switches to bucket reconciliation. A run exceeding 30 seconds writes one `warn` record to the file log. Set `LLMUSAGE_LOG=info` for phase boundaries or `debug` for individual pages. After sync, each skipped legacy source has a summary with its retained event count and recovery steps.

## Codex tracer

```powershell
llmusage codex-tracer
llmusage codex-tracer --port 9876
llmusage codex-tracer --no-open
llmusage codex-tracer --rebuild
```

`codex-tracer` is a Codex-only local dashboard. It reads rollout JSONL from `$CODEX_HOME/rollout/` or `~/.codex/rollout/`, builds a separate `~/.llmusage/codex-tracer.db`, and serves a dedicated browser UI with detailed token accounting and thread tracking.

## Safety defaults

- No account login, device token, upload queue, or remote usage API call. SSH remote import is a user-triggered pull of normalized fields from a host you register; it does not upload usage.
- Ordinary `llmusage sync` defaults to keeping legacy token-accounting history, skipping writes, and warning that repair is explicit `llmusage sync --rebuild --source <source>`. When stdin, stdout, and stderr are all terminals, with no `--json-events`, `--rebuild`, or effective day limit (including saved settings), users can explicitly accept loss for `antigravity` or `antigravity_ide` to rebuild that product in the same run; all other legacy sources remain skipped. Claude Code, Codex, Grok Build, Kimi Code, and Oh My Pi (OMP) use this ordinary-sync vs explicit-rebuild split.
- Normal `llmusage sync` keeps imported usage when original source files are missing.
- Sync diagnostics distinguish source failures from malformed records, skipped records, and incomplete token accounting. Record diagnostics show at most eight samples per source and report the number omitted. File-level `SKIPPED` in the `sync --verbose` pipeline table has a separate meaning.
- Empty Antigravity CLI sessions sync quietly. When a request needs the CLI directory to identify its product, sync reports that its tokens were counted. Check `llmusage source-status` for a sample from the latest sync.
- `llmusage sync` ends with the last seven days of tokens and estimated cost, grouped by date and source. Token counts use decimal `k/m/b` after summing. Use `llmusage daily --json` for exact counts. `llmusage sync --verbose` shows the per-source pipeline table (files, events, bytes, timings) instead.
- Antigravity checks tracked-input coverage before usage decoding. When every selected product is blocked, sync preserves history and returns without decoding usage. The check still discovers and fingerprints files. A tracked path outside current discovery is reported separately from a physically missing file.
- `llmusage sync --recent-days N` imports only the latest UTC event window (`1..=3650`) without advancing full-history cursors. `--parallelism` accepts `1..=32`. Each flag overrides just its field for this run. An explicit rebuild ignores the saved day limit.
- Ordinary sync with a saved or explicit day limit skips older accounting and preserves history. For an interactive Antigravity CLI or IDE recovery choice, clear shared `sync.recent_days` and run `llmusage sync` without `--recent-days` or `--json-events`, with all three streams attached to a terminal. Redirected runs never prompt.
- `llmusage sync --rebuild` refuses lossy rebuilds unless you also pass `--allow-lossy-rebuild`.
- Grok keeps older usage queryable during ordinary sync. Restore the original `~/.grok/sessions` tree or set `GROK_HOME` to its parent, then run `llmusage sync --rebuild --source grok`. A complete replay replaces local Grok history and its accounting marker in one transaction. Loss consent for one missing sidecar still requires the remaining files to cover their stored turns.
- `llmusage sync --rebuild --source antigravity` stages native input before atomically repairing CLI parser history; hook-era rows are retained with a historical-accounting warning. Use `--source antigravity_ide` for IDE. Ordinary sync preserves older accounting and asks for explicit repair, unless confirmed via the interactive terminal prompt.
- `llmusage serve` keeps and shows existing data plus the accounting warning. It does not implicit-rebuild. A broken legacy source does not stop dashboard startup.
- Ordinary sync ignores CLI `--allow-lossy-rebuild` because it does not rebuild automatically. Use the interactive prompt for Antigravity or `llmusage sync --rebuild --source <source>` explicitly; add `--allow-lossy-rebuild` only when you accept clearing unrebuildable history.
- `llmusage diagnostics --forget-file <PATH> --source <SOURCE>` is the explicit write path for intentionally ignored source files.
- `llmusage logs` queries local runtime logs and recent command audit rows without changing report stdout or `sync --json-events` stdout contracts.
- `llmusage serve --public` exposes only aggregate dashboard totals/trends/models/sources/costs plus a minimal health response. Use the default loopback listener, normally through an SSH tunnel, for projects, logs, diagnostics, jobs, behavior detail, Usage analysis, and writes.
- `llmusage export html` omits the runtime directory and cursor keys from `snapshot.json`. Review project labels, hosts, usage totals and error messages before sharing the bundle.
- `llmusage catalog apply <file>` and `doctor --refresh-pricing <file>` read local catalog files; URLs are refused.

## Documentation

- [Guide](./docs/guide/getting-started.md)
- [Codex tracer guide](./docs/guide/codex-tracer.md)
- [Dashboard](./docs/dashboard/index.md)
- [CLI reference](./docs/reference/cli.md)
- [Safety](./docs/safety/index.md)
- [Architecture](./docs/architecture/index.md)

Development gate:

```powershell
just ci
```
