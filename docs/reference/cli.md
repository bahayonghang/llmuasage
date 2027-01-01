# CLI reference

This page describes the CLI for version `2.3.0`. Top-level help uses a compact table; root and nested help and argument diagnostics follow the saved interface language.

## Top-level help

```powershell
llmusage setting language en
llmusage help
llmusage --help
llmusage -h
llmusage --help --zh
llmusage help --zh
```

`llmusage help`, `llmusage --help`, and `llmusage -h` follow the saved language. Use `llmusage help <COMMAND>` or `llmusage <COMMAND> --help` for command-specific help. Adding `--zh` to any help invocation (`--help --zh`, `-h --zh`, `help --zh`, or `<COMMAND> --help --zh`) forces Chinese for that invocation without saving a preference.

## Interface language

### `llmusage setting [language en|zh|zh-CN]`

```powershell
llmusage setting
llmusage setting language en
llmusage setting language zh-CN
llmusage --home .\work-profile lang zh-CN
llmusage --home .\work-profile daily --help
```

Simplified Chinese is the default for new profiles and older profiles with no language preference. A saved English preference takes precedence over the system locale. `en` and `zh` are the saved language codes; `zh-CN` is an alias saved as `zh`. This setting covers CLI help, argument errors, human command/report/console text, supported log replay, and new `dash`/`tui` sessions. Commands, flags, enum values, reason codes, units, model names, and user data retain their original values.

Preferences live in `<runtime-root>/cli-settings.json`. Root precedence is explicit `--home` > `LLMUSAGE_HOME` > `~/.llmusage`, so each profile has its own language. `clean` retains its exception: explicit `--home` or the default root, ignoring `LLMUSAGE_HOME`. Reading preferences, help, version, argument errors, and non-interactive `setting` or `lang` do not create the root, logs, or database. If the settings file is invalid or unreadable, the CLI prints one Chinese repair diagnostic and leaves the file intact.

When stdin, stdout, and stderr are terminals, `llmusage setting` shows the current interface language. Move the `>` marker between **简体中文** and **English** with the arrow keys. Enter saves, and Esc or q cancels. Redirect any stream to print the current value and copyable commands without waiting for input. `setting language` and `lang` save to the same profile and confirm in the new language.

The compatible `lang` command needs no initialization, database, or worker lock. When stdin, stdout, and stderr are all terminals, it offers `English` / `中文（简体）`; empty input, `q`/`Q`, or EOF cancels without saving. Otherwise it prints the current language and explicit setting commands without reading stdin. Explicit `lang en|zh|zh-CN` saves the choice; a failed save reports an error and preserves the old complete file.

Each CLI invocation reads the setting once. A running terminal dashboard keeps its startup language; exit and reopen after a change. There is no live TUI language menu. Browser/desktop dashboards and exported HTML keep their independent language behavior. JSON/NDJSON/SSH/HTTP payloads and persisted diagnostics/file logs remain canonical; external errors and historical logs without supported presentation metadata may retain original detail. `--locale` is a separate report compatibility value, not an interface-language switch.

## Global options

```text
Usage: llmusage [OPTIONS] [COMMAND]
```

| Option | Meaning |
| --- | --- |
| `--home <PATH>` | Override `LLMUSAGE_HOME` and the default `~/.llmusage` runtime root |
| `--since <YYYY-MM-DD\|YYYYMMDD>` | Inclusive start date for report commands |
| `--until <YYYY-MM-DD\|YYYYMMDD>` | Inclusive end date for report commands |
| `--json` | Emit stable JSON for supported report commands |
| `--breakdown` | Include per-model breakdown rows or payloads where supported |
| `--order asc\|desc` | Sort report rows by period/activity |
| `--timezone UTC\|local\|+08:00` | Report timezone. `local` resolves the system IANA timezone and applies the offset for each date, including DST. If resolution fails, it uses the current fixed local offset. |
| `--locale <LOCALE>` | Report compatibility value: `en-US`, `zh-CN`, or `ja-JP`; does not select CLI/TUI language or introduce locale-specific number formatting |
| `--compact` | Use a narrower table layout |
| `--no-cost` | Hide cost columns and cost fields from report output |
| `--source codex\|claude\|opencode\|antigravity\|antigravity_ide\|antigravity_app\|kimi_code\|pi\|omp\|grok` | Restrict a top-level report or sync command to one source |
| `--host <LABEL>` | Restrict a report to one registered host label |
| `-A, --by-agent` | Add nested source rows to unified report JSON |
| `--sections daily\|weekly\|monthly\|session` | Add report periods to one combined output |
| `--all` | Show full daily history instead of the default last 7 days |
| `--instances` | Group daily rows by project/instance |
| `--project <PROJECT>` | Filter by project label, hash, or reference |

## Runtime logging

`llmusage` writes structured runtime diagnostics to local-only NDJSON shards at `~/.llmusage/logs/llmusage.ndjson.*` by default. Each line is one JSON object.

| Environment variable | Meaning |
| --- | --- |
| `LLMUSAGE_LOG=off\|error\|warn\|info\|debug\|trace` | Controls the local NDJSON log file; default is `warn` |
| `RUST_LOG=...` | Continues to control console stderr logging |

File logging does not write to report stdout and does not change `sync --json-events` stdout. Shards rotate at 10 MiB while the process is running and retain at most 30 MiB, seven files, and seven days. `logs` and `diagnostics` status include retained size/count plus dropped-event and maintenance-failure counters.

Human console messages and supported `logs` replay follow `lang`, using stable message metadata. Stored messages, fields, levels, filters, and historical records are not rewritten. Unknown or third-party details remain identifiable as original detail.

Live console WARN tags are yellow and ERROR tags red when stderr is a terminal. `NO_COLOR` or `LLMUSAGE_NO_COLOR` disables styling. Redirected stderr and NDJSON files contain no ANSI escapes. `LLMUSAGE_PROGRESS` selects the progress renderer independently of console tag colors.

## Report commands

Report commands read the local database only.

### `llmusage` / `llmusage daily`

```powershell
llmusage
llmusage daily --all
llmusage daily --source codex --since 20260501 --until 20260518
llmusage daily --json --breakdown
```

Default command. Shows daily token and estimated-cost usage. Daily, weekly, and monthly text output uses aggregate and per-source rows with localized labels (`All` / `Agent` in English); CLI JSON is camelCase and adds nested source rows when `--by-agent` is set.

### `llmusage weekly`

```powershell
llmusage weekly
llmusage weekly --since 2026-05-04 --until 2026-05-10
llmusage weekly --by-agent --json
```

Groups usage by the Monday that starts each week.

### `llmusage monthly`

```powershell
llmusage monthly --breakdown
```

Groups usage by month.

### `llmusage session`

```powershell
llmusage session
llmusage session --id <ID>
llmusage session --project my-repo
```

Groups usage by source session. `--id <ID>` accepts an exact or partial session id.

### `llmusage <source> <period>`

```powershell
llmusage claude daily
llmusage codex monthly --json
llmusage opencode weekly --no-cost
llmusage antigravity session
llmusage antigravity-ide session
llmusage antigravity-app session
```

`claude`, `codex`, `opencode`, `antigravity`, `antigravity-ide`, and `antigravity-app` each host `daily`, `weekly`, `monthly`, and `session`. A focused command injects the matching source filter, has the same data as `<period> --source <source>`, and removes the `Agent`/`Detected` comparison layer. Its JSON has no `agent` or `agents` fields. A duplicate matching `--source` is accepted; a conflicting value is rejected. `blocks` is deliberately not available in this tree.

This is a uniform llmusage extension, not a source-by-source reproduction of ccusage's capability matrix.

### `llmusage blocks`

```powershell
llmusage blocks --active
llmusage blocks --recent
llmusage blocks --token-limit max
llmusage blocks --session-length 5
```

Shows 5-hour usage blocks and burn-rate projections.

### `llmusage statusline`

```powershell
llmusage statusline
llmusage statusline --no-cache
llmusage statusline --refresh-interval 10 --cost-source llmusage
```

Prints one statusline-friendly usage summary. Its labels follow `lang`; model names, units, and numerical values retain their semantics. Caches are separate at `statusline-cache/latest.en.txt` and `latest.zh.txt` under the runtime root; another language's cache and legacy `latest.txt` are never used as a fallback.

## Setup and sync commands

### `llmusage init`

```powershell
llmusage init
```

Creates the local runtime and bootstraps the usage database. It does not modify third-party tool configuration.

### `llmusage sync`

Ordinary sync uses [shared sync settings](./sync-policy). `--source`, `--recent-days` and `--parallelism` override their own fields for one run. A supported path environment variable takes precedence over a saved location and then automatic discovery. An empty local selection leaves enabled remotes independent. Older clients ignore this file.

With 7 days and 2 workers saved, `llmusage sync --recent-days 1` still uses 2 workers. `llmusage sync --parallelism 1` still imports 7 days. Then `llmusage sync` uses both saved values again. A rebuild ignores the saved window. Its own explicit `--recent-days` and existing replay checks still apply.

```powershell
llmusage sync
llmusage sync --source codex
llmusage sync --source kimi_code
llmusage sync --source pi
llmusage sync --source grok
llmusage sync --rebuild --source grok
llmusage sync --recent-days 1
llmusage sync --recent-days 30 --parallelism 4
llmusage sync --json-events
llmusage sync --verbose
llmusage sync --rebuild
llmusage sync --rebuild --allow-lossy-rebuild
```

`--source`, `--recent-days`, and `--parallelism` use the same validation contract as `POST /api/jobs` and the public `JobRegistry` API. Invalid values fail with stable codes: `unknown_source`, `invalid_recent_days`, or `invalid_parallelism`.

Imports local sources, then pulls enabled registered SSH remotes. One unreachable remote is skipped with a warning; the process exit code stays success if local sync succeeded. Uncontacted remotes are not swept to `missing` and do not block `--rebuild`. `--json-events` also emits `remote_host_started`, `remote_host_finished`, and `remote_host_skipped`.

OpenCode supports the legacy `message`/`session` tables and v2 `session_message`/`session_v2`. V2 imports completed assistant messages, including `model.id`, token channels, and inline tools; unfinished messages remain eligible after completion. Repeated sync deduplicates message and tool facts. `--recent-days` does not advance the persistent cursor. An uninitialized SQLite database is reported without clearing imported history; unknown or incomplete schemas still fail explicitly.

Before source scanning, bootstrap may upgrade an unpinned embedded pricing catalog and reprice historical events. Ordinary sync detects selected legacy token-accounting sources, keeps that source's existing data, skips that source's writes for the round, and warns that repair is `llmusage sync --rebuild --source <source>`. When stdin, stdout, and stderr are all terminals, with no `--json-events`, `--rebuild`, or effective day limit (including saved settings), users can explicitly accept loss for `antigravity` or `antigravity_ide` to rebuild that product in the same run; all other legacy sources remain skipped. Claude Code, Codex, Grok Build, Kimi Code, and Oh My Pi (OMP) must use this ordinary-sync vs explicit-rebuild split.

Human stderr reports catalog versions, processed/total events, bucket reconciliation, explicit-repair warnings for skipped legacy sources, remote-host skip warnings, and elapsed completion time. `--json-events` writes the same lifecycle to NDJSON-only stdout, including remote-host events and the existing pricing events. Ordinary sync does not emit `token_accounting_repair_finished` as success. A current catalog or pinned snapshot/overlay emits no pricing events. Use `--allow-lossy-rebuild` only with an explicit `--rebuild`. Ordinary sync can ask for loss confirmation for Antigravity CLI or IDE only with three terminal streams, no `--json-events` and no day limit. Either a saved window or `--recent-days` disables that prompt. Keep the old history or review backups before running `llmusage sync --rebuild --source <source>`.

Set `LLMUSAGE_LOG=info` for structured pricing start/reconcile/finish file records, or `debug` for throttled page progress. The default `warn` file level records one liveness warning if repricing continues beyond 30 seconds; terminal progress remains visible at every file-log level.

By default the human stdout summary shows the last seven local days (today included) from the database, using the same query, window, and timezone as `llmusage daily`, and sums the exact integers available from `llmusage daily --json`. Columns are `Date`, `Source`, `Input`, `Output`, `Cache Create`, `Cache Read`, `Total Tokens`, and `Cost (USD)`. Dates run newest first with the date only on a day's first row, sources are sorted by cost, a `Subtotal` row follows any day with more than one source, dividers separate days, and `TOTAL` covers the window. `--source` limits it to one source. A trailing `*` marks rows with unpriced events (cost is a lower bound). An empty week prints `No usage in the last 7 days.`; other ranges use `llmusage daily --since/--until`. A final line digests this run (files, events seen, events written including re-imported ones, bytes, parse/write time); undetected sources share one `Not detected:` line. If the usage query fails, sync still succeeds and prints `Usage summary unavailable` on stderr. Startup stderr folds schema migrations into one `✓ Database schema upgraded to vN (…)` line and hides lock acquisition under one second. The five token columns abbreviate values of 1,000 or more with decimal `k/m/b` and up to two fractional digits. For example, 999,999 displays as `1m`. Only source names have accent colors. Subtotals use the terminal foreground and the weekly total is bold below a divider. Redirecting stdout or setting `NO_COLOR` or `LLMUSAGE_NO_COLOR` gives plain text. Narrow terminals hide both cache columns before shortening source names. Numeric cells keep their full displayed value. Repair hints print commands without quotes or trailing punctuation so they can be copied as-is.

With `--verbose` (not combinable with `--json-events`), the summary is instead one closed grid with ten columns: `SOURCE`, `FILES`, `CHANGED`, `SKIPPED`, `SEEN`, `COMMITTED`, `STORED`, `BYTES`, `PARSE`, and `WRITE`. It has an outer frame, vertical cell borders, a header separator, one row per source, and a separator before `TOTAL`; labels follow `lang`. Completed progress remains on stderr and is not repeated as permanent success lines. Diagnostics appear after the bottom border, grouped by source with faults separated from record/accounting information. Protected or blocked sources show `COMMITTED = 0`, retained `STORED`, `CHANGED = 0`, `BYTES = 0`, `WRITE = 0`, and `FILES` showing the discovered file count from read-only coverage. `skipped` is derived from existing cursor/fingerprint evidence for file-backed sources and from the OpenCode SQLite high-water cursor for DB-backed sync. `committed` is the newly inserted event delta after SQLite dedupe. Redirected output has no ANSI escapes, and narrow terminals use compact headers without truncating numeric values; full numbers can still exceed a very narrow terminal. See the [captured fixture example](../guide/first-sync#import-all-sources).

Grok historical repair requires an unbounded rebuild. With current or empty Grok history, a windowed rebuild can still import recent events and sync other sources. It leaves the Grok full-history cursors and version unchanged. A later unbounded sync can finish a first import. If recent precise records would overlap stored context estimates, the window keeps the estimates until an unbounded replay can reconcile their turns. Ordinary sync keeps legacy rows and reports the input inventory. For a missing root or sidecar, restore `~/.grok/sessions` or set `GROK_HOME` to the directory containing `sessions`. A full or Grok-only rebuild validates files before replacing local Grok usage, buckets, cursors, file inventory and accounting version together. `--allow-lossy-rebuild` can discard history outside the available inputs, including all local Grok history if the entire root is missing. Access errors, damaged files, cancellation and failed commits preserve the prior Grok state.

Record diagnostics below the table distinguish malformed records, oversized records, intentional skips, and accounting anomalies. Each source retains at most eight record samples. The summary states the total count and the number of samples omitted. A sample can show a stable reason, its location value, and a safe file basename together. JSONL samples use `@` for a nonzero byte offset. ZCode samples use `timestamp_ms=` for the existing millisecond timestamp locator. Full private paths, path hashes, and record bodies are not printed. The diagnostic `skipped` count refers to records; the table's `SKIPPED` column refers to files.

For Antigravity CLI and IDE, a missing product table, an empty product table or source enum 0 permits directory attribution. A recognized empty database completes quietly. Sync reports directory attribution once per product when it imports usage that depends on the directory. The verbose view and `source-status` show representative reasons and an available database basename. Repeated reasons contribute to the class totals and share a sample. When a database is unreadable or its schema is unknown, sync reports the fault and retains earlier usage.

Codex records above the 4 MiB limit whose prefix proves they are not `token_count` records (such as large messages or tool outputs) are silently skipped while the bounded reader continues to later usage records; unreadable `token_count` or unclassified prefixes still report `oversized` faults. Pi, Oh My Pi, and Cindy records above the limit are recovered when their complete `usage` fits inside the 4 MiB prefix (Oh My Pi writes a large `providerPayload` after it); other oversized records from these sources are likewise silently skipped when the prefix proves they are not assistant messages. Lines read before this recovery existed are backfilled with `llmusage sync --rebuild --source omp` (or `pi` / `cindy`). Antigravity `metadata_unreadable` failures print a sync warning with a closed `metadata_*` reason and the full cause, also kept in `llmusage logs --level warn`. Grok records marked `usageIsIncomplete` retain their reported token values and an accounting warning. The parser does not replace those values with fallback estimates. These informational diagnostics do not mean that the entire source failed.

Source failures, such as a missing tracked Antigravity database, are separate from malformed record counts. The stored source status retains the failure after the command exits. A blocked source keeps its imported history and cannot be certified as a clean accounting repair. File inventory reflects the most recent completed observation; a stored `live` state does not prove that a path exists now.

Record diagnostic totals count notices, which need not represent distinct records or failed sources. Recovery prompts default to keeping history: `k`/`K`, empty input, EOF, read failure, or two invalid attempts keep it; `r`/`R` explicitly accepts loss only within the terminal/flag gate above. Prompts distinguish preserved events, current/new inputs, physical absence, still-present out-of-scope inputs, and unreadable/incomplete discovery. Coverage counts are not an exact event-loss estimate. Access/discovery failures must be repaired before retrying.

`WRITE` reports recorded writer elapsed time. Ordinary shard timing includes provider mapping, transaction start, resets, persisted facts and cursors, and commit; host-prefix preparation and in-memory behavior deduplication occur before that timer. Antigravity records each product's apply and marker time separately, excluding the shared group reset, transaction start, and commit. Do not add those product values to estimate the entire transaction. `PARSE` is the remaining source-stage time after recorded `WRITE`, so it is not a measure of parser CPU time. `BYTES` follows each reader's input accounting, which can include inventoried file sizes; it is not a physical disk-I/O measurement.

Antigravity checks coverage of tracked inputs after discovering and fingerprinting the CLI, IDE and App roots. When all selected products are blocked, sync returns before usage decoding. The check still performs filesystem work. A run with only some products blocked keeps cross-root decoding to resolve copied databases and native product ownership.

Coverage diagnostics distinguish physically missing paths, existing tracked paths outside current discovery (including legacy JSON inputs or a changed root), and access or discovery failures. Restore the original supported input or correct the root/access configuration before retrying. `--allow-lossy-rebuild` accepts unrebuildable history loss only with an explicit rebuild; access and discovery failures still block replacement. Failed coverage checks do not advance usage cursors or the last successful inventory observation.

### `llmusage remote`

```powershell
llmusage remote add <label> <ssh-target> [--command <path>]
llmusage remote list
llmusage remote remove <label>
llmusage remote sync
llmusage remote sync --host <label>
```

Registers, lists, removes, or imports SSH remote hosts. `add` probes `ssh <target> <command> --version` and `remote handshake` before it writes a host row. `remote sync` imports shards only; it does not run local parsers. `llmusage sync` includes every enabled registered SSH host after the local driver.

`remote list` shows enablement, last successful contact, watermark and status. Both bulk commands skip disabled hosts. `remote sync --host <label>` explicitly includes that one registration for this invocation. A local recent-days window has no effect on an SSH pull, which resumes from that host’s watermark.

Use [SSH settings](./sync-policy#manage-ssh-hosts) to test, enable or disable hosts. `remote add` enables a host on success. `remote remove` keeps imported history. Choose a new label if a different destination still has usage history under the old one. Only the existing explicit `--delete-usage --yes` pair deletes that host’s imported records when removing it.

## Status and diagnostics

### `llmusage status`

```powershell
llmusage status
```

Prints a human-readable database, source, and recent-run summary.

### `llmusage source-status`

```powershell
llmusage source-status
```

Prints parser-backed source and monitor-only platform status, grouped by host. Each host has one read-only lifecycle state: `never_contacted`, `unreachable`, or `idle`. `live` is a sync-event signal only.

Run `llmusage sync --source antigravity_app` to import verified desktop SQLite metadata from `~/.gemini/antigravity/conversations/*.db` (`GEMINI_CLI_HOME` overrides the base). Query it with `llmusage daily --source antigravity_app --json --all`. A request with the same provider or response ID and matching counts in the App original and its CLI continuation counts once under App. Distinct native CLI attempts count under CLI. A native CLI import that rewrites IDs remains unverified.

To check old ownership, compare `daily --source <id> --json` for all three source IDs over the same dates. A filtered sync that detects a transfer asks for `llmusage sync` without a source or date limit. On an isolated copy of the llmusage database and all three regular input roots, compare the per-source reports and combined totals before and after that sync. Complete matching evidence permits atomic reattribution. App-root enum 1 and enum 22 attribute to `antigravity_app`; missing/unspecified App metadata or enum 22 outside the App root stays `unresolved_product_metadata` in `source-status` with its safe basename. Missing originals or conflicting ownership preserve the affected history.

For SSH shard streams, an older receiver that does not recognize `antigravity_app` rejects a header listing it. Use the existing CLI/IDE source filters when collecting those products, or update the receiver to import all three.

### `llmusage diagnostics`

```powershell
llmusage diagnostics
llmusage diagnostics --out .\llmusage-diagnostics.json
llmusage diagnostics --forget-file <PATH> --source codex
```

Emits machine-readable diagnostics. `--forget-file` marks a source file as `deleted_by_user` and removes its cursor row.

### `llmusage doctor`

```powershell
llmusage doctor
llmusage doctor --json
llmusage doctor --refresh-pricing .\litellm-prices.json
```

Runs health checks. `--refresh-pricing <PATH>` validates a complete internal-v1, catalog-v2, or native LiteLLM base snapshot, stores a content-addressed copy under `~/.llmusage/pricing/`, clears any active overlay, and recomputes per-event costs. URLs are refused. This option replaces the complete base; it is not an incremental overlay.

### `llmusage catalog`

```powershell
llmusage catalog apply .\pricing-overlay.json
llmusage catalog status
llmusage catalog status --json
llmusage catalog reset
```

`catalog apply` validates and activates a local v2 overlay. The overlay is always merged with its recorded base, so applying a second overlay does not stack it on the previous effective catalog. Models with an existing `id` are replaced as complete definitions; `remove_models` fails when an id is unknown. Activation stores content-addressed base/overlay/effective files and recomputes persisted event and bucket costs before switching catalog metadata.

`catalog status` distinguishes the base, optional overlay, and effective catalog. JSON output includes each layer's declared version, runtime identity, schema version, file, model count, expanded source-rule count, and `rebase_available`.

`catalog reset` removes the overlay and restores its recorded base. A snapshot base remains pinned; an embedded base returns to the current embedded catalog. With no overlay, reset is idempotent.

Minimal overlay:

```json
{
  "schema_version": 2,
  "kind": "overlay",
  "version": "team-pricing-2026-07",
  "models": [
    {
      "id": "team-model",
      "sources": ["codex", "opencode"],
      "matches": [
        { "value": "team-model", "mode": "exact" }
      ],
      "rates": {
        "default": {
          "input_per_mtok": 1.0,
          "cached_per_mtok": 0.1,
          "cache_creation_per_mtok": 1.25,
          "output_per_mtok": 6.0
        },
        "tiers": [
          {
            "name": "long_context",
            "prompt_tokens_above": 272000,
            "input_per_mtok": 2.0,
            "cached_per_mtok": 0.2,
            "cache_creation_per_mtok": 2.5,
            "output_per_mtok": 9.0
          }
        ]
      },
      "context_window": 1050000
    }
  ],
  "remove_models": []
}
```

`exact` matches only the normalized complete model id. `family` also accepts dash/dot-normalized family suffixes. Exact matches win over family matches, then the longest matcher wins. `version` is an audit label and never controls a file path. Tier thresholds are selected per `usage_event` from input + cache-read + cache-creation tokens; bucket totals never trigger a tier again.

### `llmusage logs`

```powershell
llmusage logs
llmusage logs --limit 50 --level warn
llmusage logs --command sync --json
```

Queries local structured runtime log entries and recent SQLite `run_log` command records. Filters are applied to the local runtime log file and the `run_log` command label; no usage raw JSON, prompts, or responses are dumped.

## Local UI commands

### `llmusage dash`

```powershell
llmusage dash
```

Interactive terminal dashboard. The old hidden `tui` command is a deprecated alias. Both use the current runtime root's saved language once at startup, including all nine panels, navigation, help/settings, source picker, sync overlay, quota, and loading/empty/error states. Exit and reopen to apply a changed `lang`; there is no runtime language switch. Browser and desktop language remain independent.

Controls: `tab`/`shift-tab` or `1`-`9` switch views; `j`/`k`, arrows, Page Up/Page Down, Home/End, or the mouse wheel select rows; `o` cycles sortable columns and `O` reverses direction; `h`/`l` change the active time window where applicable; `s` opens the source picker; `r` refreshes dashboard data; `R` toggles data auto-refresh; `m` toggles hidden Usage emails; `y` opens Source Sync / Platform Monitor; `x` runs sync through the existing sync worker lock with shared settings; `?` opens help/settings; and `q` exits. Daily/Monthly Enter opens detail and Esc returns; Stats Enter selects a day, graph clicks open its breakdown, and Esc closes that selection.

Usage checks quota on entry for [enabled providers](./sync-policy#quota). The selected account shows the reading's source and UTC update time. The cache lifetime defaults to 5 minutes. `r` skips the time check. Disabling a provider hides its readings and prevents credential checks and requests, even on refresh. Each provider without a reading has its own status above the accounts table. A failed request leaves successful readings visible. The app hides unrecognized error text from older caches. `m` reveals addresses temporarily after rechecking permissions. Leaving Usage hides them again. `R` does not poll quota APIs. Existing CLI credentials are read-only, emails are hidden by default, and provider/model/account values remain unchanged. The `y` overlay shows source sync and monitored platforms. `x` does not automatically accept a lossy rebuild. Language changes do not alter shortcuts, sorting, selection, mouse navigation, themes, or NoColor behavior.

### `llmusage serve`

```powershell
llmusage serve
llmusage serve --port 37421
llmusage serve --public --no-open --port 37421
```

Starts the full web dashboard and local JSON API on `127.0.0.1` by default. Startup keeps existing usage and shows the token-accounting warning; it does not implicit-rebuild, and an unparseable legacy source does not stop the dashboard. `--public` binds `0.0.0.0` but exposes only the read-only aggregate dashboard allowlist (`/`, assets, `/api/dashboard`, and `/api/health`); projects, logs, diagnostics, jobs, behavior/Explorer detail, and writes remain loopback-only. The public aggregate view has no authentication or TLS. `--no-open` suppresses browser launching, and SSH sessions skip the automatic browser launch automatically. Use loopback through an SSH tunnel when remote access needs the full local API.

SSH is also a data channel: `llmusage remote add` / `llmusage sync` pull normalized shards from a user-owned host. That path is separate from dashboard tunneling.

### `llmusage codex-tracer`

```powershell
llmusage codex-tracer
llmusage codex-tracer --port 9876
llmusage codex-tracer --no-open
llmusage codex-tracer --rebuild
```

Starts the Codex-only local dashboard. It reads rollout JSONL from `$CODEX_HOME/rollout/` or `~/.codex/rollout/`, writes a separate `codex-tracer.db`, and serves a dedicated browser UI with detailed token accounting and thread tracking.

### `llmusage export html`

```powershell
llmusage export html
llmusage export html --out .\llmusage-report
```

Writes a static dashboard bundle. `snapshot.json` omits `archive_root` and `cursor_key` but keeps cursor status and recent failures. Exporting does not change local sync cursors.

## Removal

### `llmusage uninstall`

```powershell
llmusage uninstall
llmusage uninstall --purge
```

Cleans up hooks, plugins, wrapper scripts, and atomic-write residue left by older llmusage releases. Only llmusage-owned entries are removed; sibling user configuration and historical backups are preserved. A no-op cleanup does not create backups or integration audit rows. Machines upgraded from a hook-enabled release should run this command once. `--purge` also removes the runtime root and its usage database.
