# First sync

`llmusage sync` imports local usage into SQLite. Report commands do not auto-sync, so run sync when the database is stale.

Profiles without a saved language start in Simplified Chinese. For the English output shown below, run `llmusage setting language en` in the same profile. You can also open `llmusage setting` and choose English with the arrow keys and Enter. The saved choice belongs to the current runtime root and also applies to new `dash`/`tui` sessions; reopen a running TUI after changing it. See [interface language](../reference/cli#interface-language) for profile selection and non-interactive behavior. Browser and desktop dashboard language remain independent.

## Import all sources

With no policy, this command tries every registered parser. When you save [shared sync settings](../reference/sync-policy), it processes only the selected local sources.

```powershell
llmusage setting language en
llmusage sync
```

Human progress is written to stderr. Startup is condensed: schema migrations collapse into one `✓ Database schema upgraded to vN (…)` line, and the worker-lock line appears only when acquiring it took at least one second. Completed progress lines are cleared instead of being repeated above the summary.

The final stdout summary shows the last seven local days of usage (today included), read from the database after the sync, with the same query, window, and timezone as `llmusage daily`. A repeat sync with nothing new still shows the whole week. The date is in the left column, newest first; under each date there is one row per source, sorted by cost, and a `Subtotal` row when the date has more than one source. A divider separates the dates, and `TOTAL` covers the window. `sync --source X` limits the table to that source. A `*` after a cost means the row includes events without a catalog price, so the cost is a lower bound. A week without usage prints `No usage in the last 7 days.` instead of a table. For other ranges, use `llmusage daily --since/--until`.

Below the table, one line digests this run: files, events seen, events written, bytes read, and parse/write time. "Written" includes events re-imported from changed files. Undetected sources share one `Not detected:` line before the diagnostics. If the usage query fails, the sync still succeeds: stderr gets one `Usage summary unavailable` line and stdout keeps the digest and diagnostics.

This excerpt comes from repeating `llmusage sync` on an isolated profile with Codex, Claude and Grok records. The run wrote zero new events. For the same dates, `llmusage daily --json` reported exactly 16,804,288 tokens across the three sources (`16.8m` below). On December 1 the three displayed input counts add up to 22.4k, while the exact sum of 22,408 rounds to `22.41k`.

```text
Sync finished:
Usage · last 7 days (2026-11-25 → 2026-12-01, local time)
┌────────────┬──────────┬────────┬────────┬──────────────┬────────────┬──────────────┬────────────┐
│ Date       │ Source   │  Input │ Output │ Cache Create │ Cache Read │ Total Tokens │ Cost (USD) │
├────────────┼──────────┼────────┼────────┼──────────────┼────────────┼──────────────┼────────────┤
│ 2026-12-01 │ claude   │     1k │     2k │           1k │        999 │           5k │      $0.04 │
│            │ codex    │     1k │    999 │            0 │        500 │         2.5k │      $0.01 │
│            │ grok     │  20.4k │   1.7k │            0 │      13.6k │        35.7k │     $0.00* │
│            │ Subtotal │ 22.41k │   4.7k │           1k │      15.1k │       43.21k │     $0.05* │
├────────────┼──────────┼────────┼────────┼──────────────┼────────────┼──────────────┼────────────┤
│ 2026-11-30 │ codex    │ 15.76m │     1m │            0 │          0 │       16.76m │     $29.70 │
├────────────┼──────────┼────────┼────────┼──────────────┼────────────┼──────────────┼────────────┤
│ TOTAL      │          │ 15.78m │     1m │           1k │      15.1k │        16.8m │    $29.75* │
└────────────┴──────────┴────────┴────────┴──────────────┴────────────┴──────────────┴────────────┘
* Includes unpriced events; cost is a lower bound.
Other ranges: llmusage daily --since YYYYMMDD --until YYYYMMDD
5 files scanned (0 changed, 5 skipped) · 0 events seen · 0 written · 0 B · parse 24ms · write 0ms · details: --verbose
```

The five token columns use decimal `k/m/b` from 1,000, with at most two fractional digits. Each subtotal and the weekly total are rounded after summing raw counts. Run `llmusage daily --json` for the exact integers. Source names have stable colors. Subtotals use the default foreground and the weekly total is bold below a divider. Redirection, `NO_COLOR`, or `LLMUSAGE_NO_COLOR` produces plain text. Narrow terminals hide both cache columns before shortening source names. Numeric cells remain intact.

### Pipeline details (`--verbose`)

`llmusage sync --verbose` replaces the usage table with the per-source pipeline grid: a closed ten-column table with the same source order, counts, units, and precision in both languages:

```text
Sync finished:
┌────────┬───────┬─────────┬─────────┬──────┬───────────┬────────┬───────┬───────┬───────┐
│ SOURCE │ FILES │ CHANGED │ SKIPPED │ SEEN │ COMMITTED │ STORED │ BYTES │ PARSE │ WRITE │
├────────┼───────┼─────────┼─────────┼──────┼───────────┼────────┼───────┼───────┼───────┤
│ codex  │     1 │       1 │       0 │    1 │         1 │      1 │ 431 B │   8ms │   1ms │
├────────┼───────┼─────────┼─────────┼──────┼───────────┼────────┼───────┼───────┼───────┤
│ TOTAL  │     1 │       1 │       0 │    1 │         1 │      1 │ 431 B │   8ms │   1ms │
└────────┴───────┴─────────┴─────────┴──────┴───────────┴────────┴───────┴───────┴───────┘
```

`--verbose` conflicts with `--json-events`; NDJSON consumers read `source_finished.stats` instead, which also carries `inserted_usage` (token fields, `cost_micro_usd`, `unpriced_events` of the events this run wrote).

If the embedded pricing catalog changed since the previous run, bootstrap reprices historical events before source scanning. Progress shows the old/new catalog versions, processed and total event counts, bucket reconciliation, and final elapsed time. This is a one-time upgrade for an unpinned embedded catalog; a current or pinned catalog skips the phase.

The `--verbose` grid includes `files`, `changed`, `skipped`, `seen`, `committed`, and `stored_events` per source. For file-backed sources, `skipped` means the stored cursor, size, mtime, head fingerprint, tail signature, and offset show the artifact is unchanged. For OpenCode, `skipped` means the SQLite high-water cursor found no newer rows. `committed` is the newly inserted event delta after SQLite dedupe; `stored_events` is the durable total currently in the database.

The other columns identify the source, reader-accounted bytes, and recorded parse/write time. `BYTES` is not physical disk I/O, `PARSE` is not parser CPU time, and adding source `PARSE`/`WRITE` values does not give whole-command wall-clock time. See the [metric boundaries](../reference/cli#llmusage-sync).

Diagnostics follow the summary, grouped by source. Source faults are separate from malformed/oversized records, intentional record skips, and accounting information. Each source shows at most eight record samples and an omitted-sample count, with stable reason codes and safe locations rather than private paths or record bodies. These counts are not a count of failed sources or necessarily distinct records; the table's skipped count refers to files.

## Import one source

An Antigravity CLI database can have no product identifier yet. A recognized empty session contributes zero tokens and completes quietly. If a request has usage and its product can only be identified by its directory, the summary explains where it was counted. To check a session, run `llmusage source-status` after the sync.

```powershell
llmusage sync --source codex
llmusage sync --source claude
llmusage sync --source opencode
llmusage sync --source antigravity
llmusage sync --source antigravity_ide
llmusage sync --source antigravity_app
llmusage sync --source kimi_code
llmusage sync --source pi
llmusage sync --source omp
llmusage sync --source grok
# gemini is no longer accepted as a source id; gemini-* model names are unchanged
```

The accepted source values match `cargo run -- --help`: `codex`, `claude`, `opencode`, `antigravity`, `antigravity_ide`, `antigravity_app`, `kimi_code`, `pi`, `omp`, `cindy`, and `grok`. `gemini` is intentionally not accepted as a source id; `gemini-*` remains a model-name prefix only.

Kimi Code reads `~/.kimi-code/sessions/**/wire.jsonl` (or `KIMI_CODE_HOME/sessions`) and imports only explicit turn-scoped `usage.record` rows. It maps non-cached input, output, cache read, and cache creation independently, preserves raw models such as `kimi-code/k3`, and ignores aggregate, zero-token, non-turn, and malformed records.

Pi reads `~/.pi/agent/sessions` (or `PI_AGENT_DIR`) as source `pi`. Oh My Pi reads `~/.omp/agent/sessions` as source `omp`. Cindy reads official `{config_dir}/Cindy/pi-agent-home/sessions` and `{config_dir}/CindyGlobal/pi-agent-home/sessions` as source `cindy`; `LLMUSAGE_CINDY_SESSION_DIRS` replaces those roots and does not read `PI_AGENT_DIR`. The three sources share one parse implementation. If a path overlaps, `pi` wins over Oh My Pi, and Cindy skips files owned by either. Cindy also omits `sessions/shared`. Assistant usage rows preserve input, output, cache read/write, authoritative total, and diagnostic reasoning tokens. Ordinary `sync` preserves legacy `pi` history and skips its writes; repair Pi-only history with `llmusage sync --rebuild --source pi`. When legacy Pi history includes OMP files, the Pi parser alone cannot recover them. Back up the runtime and review every input before a full `llmusage sync --rebuild`, which also rebuilds other sources. Once that repair is complete, ordinary sync can import `.omp` files under `omp`; later provider, project, cost, and behavior backfill uses `llmusage sync --rebuild --source omp`. The local admission evidence includes real Oh My Pi samples and sanitized Pi-compatible fixtures; this machine had no Pi-only sample, so Pi-specific format changes remain an explicit evidence gap.

Grok Build reads only direct sidecars under `~/.grok/sessions/*/*/` (or `GROK_HOME/sessions`). Version 1.0.45 writes numbered turn deltas in `usage.json`. Completed usage in `updates.jsonl` must agree with the ledger when both exist. A partial write or ambiguous match keeps the previous events and cursor until the files converge. Older sessions can use completed usage by itself, or a total-only approximation from context counters. The 2.x writer still needs native verification. Cost remains `unpriced`. A changed sidecar triggers a session replay. Ordinary sync preserves prior rows if a tracked sidecar disappears. Explicit loss consent covers only history attributable to missing inputs. A truncated file that remains on disk still blocks the rebuild.

Other platforms can appear in `llmusage source-status` or the `dash` source picker as monitor-only candidates. They stay parserless until sanitized fixtures, token semantics, sync-twice tests, cursor/fingerprint regression tests, and privacy review exist.

Reasonix remains monitor-only: current session JSONL has no replayable per-turn usage fields, while older telemetry sidecars are mutable cumulative summaries. Importing those sidecars as events would create weak cursor semantics and double-counting risk, so they are not a fallback parser input.

## Emit NDJSON progress

```powershell
llmusage sync --json-events
```

This mode prints lifecycle and progress events as NDJSON on stdout. Pricing upgrades add `pricing_upgrade_started`, throttled `pricing_upgrade_progress`, `pricing_bucket_reconcile_started`, and `pricing_upgrade_finished` in that order. Use it for wrappers or UI adapters that need machine-readable progress.

`lang` changes human stderr context only in this mode: stdout NDJSON keys, codes, enum values, and numeric semantics retain their machine contract, with no language menu or human summary mixed in. Stored diagnostics/file logs and SSH/HTTP payloads also retain canonical values; human console and supported log replay follow the selected language.

On a terminal, the processed count, total and percentage update on one line until bucket reconciliation begins. Redirected stderr prints plain progress lines. A recomputation exceeding 30 seconds leaves one warning in the file log. Set `LLMUSAGE_LOG=info` for phase boundaries or `debug` for page progress.

The final summary names each skipped legacy source and shows how many historical events it kept. For Grok it checks the discovered inputs and shows the rebuild command on its own line. If inputs are missing, restore the original files under `~/.grok/sessions` or correct `GROK_HOME` before running it.

If you cancel during source import, the summary reports the cancellation and keeps the counts for writes that completed.

## Recent-ready signal

```powershell
llmusage sync --recent-days 1
```

`--recent-days` imports only events whose UTC timestamp is inside the requested window (valid range: `1..=3650`). File-backed sources still inspect records when metadata alone cannot safely exclude them, while OpenCode pushes the cutoff into its SQLite query. Bounded imports never advance the full-history cursor. To recover older events, clear the shared recent-day limit in **Settings → Data & Sync → Sync window and concurrency**, then run `llmusage sync` without `--recent-days`. Use `--parallelism 1..32` to set the parser worker limit.

## Rebuild safely

```powershell
llmusage sync --rebuild
```

`--rebuild` reparses selected sources. Antigravity first stages native SQLite, then atomically replaces attributed parser history while retaining unattributed hook rows. Missing source files block rebuild by default; `--allow-lossy-rebuild` accepts missing-file loss, never unreadable or failed database parsing.

Token accounting is versioned per parser source. Databases containing rows
from an older accounting contract remain readable. Ordinary `llmusage sync`
preserves each selected legacy source's history, cursors, and accounting marker,
skips its imports, and warns that an explicit rebuild is required. When stdin, stdout, and stderr are all terminals, with no `--json-events`,
`--rebuild`, or effective day limit (including saved settings), you can explicitly accept loss for
`antigravity` or `antigravity_ide` to rebuild that product in the same run;
all other legacy sources remain skipped. Other current sources can still sync.

The recovery prompt identifies the source, preserved event count, current/new inputs, and any physically missing, still-present but out-of-scope, unreadable, or incompletely discovered inputs. These are coverage facts, not an exact forecast of lost events. `k`/`K`, empty input, EOF, read failure, or two invalid attempts keep history by default; `r`/`R` explicitly accepts discarding history from missing or out-of-scope inputs and rebuilding from currently parseable files. Unreadable inputs or incomplete discovery require restoring access and retrying; acceptance cannot bypass that protection. The CLI `--allow-lossy-rebuild` flag does not enable automatic rebuilding during ordinary sync.

Restore any missing source files, then explicitly rebuild the affected source:

```powershell
llmusage sync --rebuild --source codex
llmusage sync --rebuild --source claude
llmusage sync --rebuild --source opencode
llmusage sync --rebuild --source antigravity
llmusage sync --rebuild --source antigravity_ide
llmusage sync --rebuild --source kimi_code
llmusage sync --rebuild --source pi
llmusage sync --rebuild --source grok
```

Antigravity's version-2 history requires repair before version-3 imports (via
the interactive terminal prompt or explicit rebuild). CLI and IDE rebuilds first
stage the complete native SQLite snapshot, then atomically replace attributed
parser rows and advance their accounting markers. A staging or transaction failure
preserves prior rows and markers. Unattributed hook-era rows remain in historical
totals under their original accounting, with a retained-history warning; they
are not converted to version 3.

`source-status` and diagnostics expose `legacy_token_accounting`,
`token_accounting_version`, and an actionable warning while a source still
needs rebuilding. After successful explicit repair, ordinary full or bounded
sync can import that source again.

`llmusage serve` detects legacy parser sources before binding the dashboard
port, preserves their history, and displays the accounting warning. It does
not rebuild them, including sources whose original inputs are missing or
unparseable. Historical reports remain available and the dashboard can start;
ordinary imports for those sources stay skipped until explicit repair.
`--allow-lossy-rebuild` is never enabled automatically.

Only pass the lossy flag when you intentionally accept clearing unrebuildable history:

```powershell
llmusage sync --rebuild --allow-lossy-rebuild
```

For a safer diagnosis first:

```powershell
llmusage diagnostics --out .\llmusage-diagnostics.json
```

## What sync writes

- `usage_event`: normalized source events.
- `usage_bucket_30m`: 30-minute UTC aggregates used by reports and dashboards.
- `usage_turn` and `usage_tool_call`: privacy-bounded behavior facts.
- `source_file`: live/missing/deleted source-file state for diagnostics.
- `source_cursor`: incremental cursors.
- `run_log` and `source_sync_status`: operational status.

Token quality labels are source descriptors, not runtime guesses: `precise` sources preserve input, output, cache read, cache creation/write, reasoning, and total channels; `total_only` sources do not claim subchannel precision; `estimated` sources are explicitly approximate; monitor-only or blocked sources are shown as unavailable/parserless instead of being imported.

For precise sources, `input_tokens` is non-cached input, cache channels are
reported separately, and parser-owned `total_tokens` is authoritative across
reports and dashboards. Reasoning remains a diagnostic subchannel and is not
added again when upstream output or total already includes it.
