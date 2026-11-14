# Verification — 2026-11-14

## Scope and authorization

User approved implementation, related regression tests and `just ci`, and generated OpenCode v2 conversations for source-backed acceptance. Existing help/Chinese work was present before this task; preserve it. No user-history rebuild, install, commit, push or release is authorized.

## Root cause and red evidence

- Read-only source schema: `message`/`session`/`part` absent; v2 `session_message`/`session_v2`/`session_part` present. Successful SQLite open is insufficient application-schema validation.
- Installed `@opencode/cli` package: 2.3.0. User-generated snapshot: 20 messages / 14 completed assistants / 19 inline tools / 0 session_part rows. No prompt, response, tool input/output or user id copied into this receipt.
- Installed llmusage 2.0.1, isolated temporary runtime root, explicit read-only OpenCode source, pricing refresh disabled: `sync --source opencode` exits 1 with `no such table: message`; isolated run log records `sync/failed`; raw archive setting is 0.
- New v2 integration test `opencode_v2_imports_completed_usage_model_inline_tools_and_raw_archive` run before parser edits: 0 passed, 1 failed, same missing-table error.

## Prerequisite discovered

Compiling tests exposed a preexisting test import typo in help.rs (`crate::i18n::Language`). Changed only that import to `crate::common::i18n::Language` so the requested verification can execute. Existing help behavior is outside this task.

## Version graph check

CLI, desktop Cargo, Tauri config, desktop package and package-lock metadata are 2.1.0. Root and desktop Cargo.lock third-party package lists compare exactly equal to HEAD; only local package versions changed. The existing `just version-sync` recipe has stale CLI-doc match text, so its metadata-only operations were applied narrowly rather than modifying the recipe. Cargo's optional dependency graph cleanup was discarded; no third-party upgrades or removals are included.

## Parser green and actual source acceptance

- Focused v2 integration regressions: 5 passed; full OpenCode integration slice: 18 passed. This includes 6 new integration scenarios overall and the existing legacy part/cursor/replacement/read-only cases.
- Built CLI reports `llmusage 2.1.0`.
- Real local v2 DB used only as read-only input, with a separate temporary llmusage home and pricing refresh off. Imported facts equal the source per-message oracle exactly: 14 usage events; input 31,830; output 2,419; reasoning 2,228; cache read 285,184; cache write 0; existing-contract total 319,433; 19 inline tool calls. Imported model set equals message JSON model ids.
- Second actual invocation uses `--json-events`: exit 0, every stdout line parses as JSON, finished event exists, message/tool counts unchanged. No ANSI in either captured invocation. Raw archive stays disabled and no raw records were written.

## Console red evidence

- New real formatter regression first failed against the unchanged formatter: expected yellow `[WARN]` prefix but received plain `[WARN]`, proving it detects the requested missing styling. Test uses English/Chinese and ANSI on/off, uncolored message bodies and unchanged parsed JSON file fields.
- Redirected real shipped-binary warning and error fixture commands contain the expected level tags and no ANSI. The deliberate broken source exits 1, as expected.
- Native terminal smoke is pending a final binary rebuild after all source writers settle; library-only test builds do not guarantee an updated standalone executable.

## Domain and console verification

- Complete sync target: **163 passed**, 0 failed (134.97s). Schema preflight unit: 1 passed. Final console formatter slice: **2 passed**, 0 failed.
- `cargo fmt --all --check` found three preexisting format-only differences in the help tuple and report-help assertions; applied rustfmt with no behavior change. Final format and diff checks pass.
- Standalone `cargo build --locked --all-features` succeeded. Native Windows PTY confirmed both streams are terminals. Rebuilt CLI shows yellow `[WARN]`, red `[ERROR]`, and the equivalent Chinese `[警告]`/`[错误]` tags. Body text resets to default color. `LLMUSAGE_PROGRESS=off` retains level-tag styling.
- Native `NO_COLOR=0` and `LLMUSAGE_NO_COLOR=0` each suppress label styling, matching presence-based sync policy. Deliberate malformed-source commands exit 1 as expected; they are fixture failures, not unresolved product failures.
- Actual console-fixture file shards parse as NDJSON and contain WARN and ERROR events without ANSI bytes; redirected actual command stderr remains plain.
- Independent review found SQL LIKE underscore wildcard could misclassify an unknown `sqlitebackup` table as empty. Reviewer changed only the system-table prefix filter to literal `NOT GLOB 'sqlite_*'` and extended the existing schema unit. Isolated old/new SQLite probe proved the classification difference; updated unit passes.

## Full local gate

Full `just ci` attempt 1 passed CI-gate checks, format, Clippy, library (1,034 passed / 19 ignored), API (3 passed), architecture (12 passed), then stopped at one preexisting help-task test (CLI 73 passed / 1 failed). Full log is retained in `research/just-ci-attempt-1.log`.

The failing test built raw `Cli::command()` metadata instead of the production `entrypoint::schema()`, so generated help flags were absent. After correcting setup, its final negative case also treated separated `--home --zh` as a value despite the option disallowing hyphenated values. Changed that fixture to the explicit `--home=--zh` spelling and added positive home/help assertions plus a formal-Clap `DisplayHelp` oracle for those same arguments. Existing product selector behavior was not changed. Targeted test now passes (1 passed / 73 filtered out), with source rustfmt applied.

Full `just ci` attempt 2 completed with **exit code 0**. Complete canonical output: `research/just-ci.log`; independent review: `research/independent-check.md`.

| Gate | Result |
| --- | --- |
| CI required-check contract self-test and check | Passed |
| Rust fmt and all-target/all-feature Clippy | Passed |
| Root Rust tests | 1,346 passed, 19 ignored by existing suite configuration, 0 failed |
| Rustdoc with warnings denied | Passed |
| Dashboard JS | 66 passed |
| Desktop frontend / Node helpers | 65 / 4 passed |
| Desktop TypeScript / Vite production build | Passed |
| Tauri Rust | 33 passed: 18 unit, 9 desktop integration, 6 quota integration |
| VitePress docs production build | Passed (8.43s) |

Post-gate root/desktop Cargo lockfiles still have exactly the original third-party package graphs; local product versions remain 2.1.0. Final diff whitespace check is clean. No additional platform/MSRV/audit/semver or GUI matrix is claimed. No install, commit, push, archive auto-commit or release was run; the existing installed CLI must be rebuilt/installed to pick up this checkout.

## Temporary acceptance directories

The three directories below were created only for this task's isolated runtime checks. Native source data remained read-only; the normalized real-source check used raw archive disabled. Their resolved parent paths were checked against the OS temporary directory before attempted cleanup.

- `C:/Users/lyh/AppData/Local/Temp/llmusage-sync-210-red-fa_h4imv`
- `C:/Users/lyh/AppData/Local/Temp/llmusage-sync-210-green-zdvczz72`
- `C:/Users/lyh/AppData/Local/Temp/llmusage-console-210-ae1ogmc_`

Automatic approval rejected the native PowerShell recursive cleanup before process creation, returning only `blocked by policy`. No cleanup action ran; these task-owned temporary directories remain. No approval bypass or alternative deletion mechanism was attempted.
