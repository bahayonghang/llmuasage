# Independent check — 2026-11-14

## Scope

Reviewed current PRD/design/implementation plan, the sample evidence, actual parser/console code and new regression tests. The user-generated v2 sample supersedes the initial empty-table deferral. Preserved the unrelated help/Chinese work and the main session's necessary import/format prerequisites. No user database writes, installs, commits, pushes or archives performed.

## Findings (fixed)

- `src/parsers/opencode.rs::source_schema`: `name NOT LIKE 'sqlite_%'` used SQL's single-character wildcard `_`, so a valid unknown table named `sqlitebackup` was excluded and its database was incorrectly classified as uninitialized. Changed to `NOT GLOB 'sqlite_*'` to exclude only the reserved literal `sqlite_` prefix. Extended the existing schema-preflight unit to require an error for that unknown application table.
- Direct isolated SQLite comparison proves the old predicate returns no tables while the corrected predicate retains `sqlitebackup`. Updated Rust unit: 1 passed, 1052 filtered out. No shared-worktree revert was used.

## Reviewed contracts

- Selected legacy/v2 page and anchor SQL remain consistent. V2 imports integer completion timestamps only, retains original creation time in archive, rescans the timestamp boundary with persisted-id skips, and leaves recent-window cursors unchanged. Legacy behavior, unknown-schema failure, empty-schema history/cursor retention and page-level atomic cursor writes have direct tests.
- V2 model object and inline tools use sample-backed fields; the adapter reuses safe evidence/fingerprints, does not persist tool output through normalized facts, does not scan unsupported session_part payloads, and does not import cached session totals or change token accounting.
- Same-shape SQL sweep: both legacy `FROM message` sites (paging and anchor) now select SQL by detected schema. Both `FROM part` sites (upper bound and page reader) are reached only by the legacy part-scan branch; the optional-table behavior remains unchanged. No unguarded legacy query path was found in the parser.
- Console styling is confined to WARN/ERROR prefixes when both stderr capability policy and writer ANSI capability permit it; reset precedes body. The pure language projector and canonical JSON file layer remain unchanged. Paired-language tests cover ANSI enabled/disabled, unchanged fields and complete line boundaries. Main session owns actual terminal evidence.
- Independently parsed root/desktop Cargo.lock: all third-party package graphs equal HEAD. Cargo/npm/Tauri local versions are 2.1.0. npm package-lock differs only in local version fields. Current README/docs version and behavior changes align with scope; unrelated preexisting help edits are preserved.

## Findings (not fixed)

None identified within the reviewed task scope. Multi-database selection, new session_part formats, session aggregate semantics and accounting changes remain explicitly outside scope.

## Verification

- `git diff --check`: pass (line-ending conversion notices only).
- Focused schema preflight: pass, 1/1.
- First full `just ci`: exit 1 in the preexisting help task's new test `language::selector_recognizes_chinese_help_across_help_routes_only`, `tests/cli/language.rs:823`, input `["llmusage", "--help", "--zh"]`. Root Rust format/Clippy passed; library tests 1034 passed/19 ignored, API 3 passed, architecture 12 passed, CLI 73 passed/1 failed. Later root domains/JS/desktop/docs were not reached. Preserved full log as `research/just-ci-attempt-1.log`.
- Main session repaired only the preexisting help test setup/fixture: use production's built `entrypoint::schema()`, and use attached `--home=--zh` to represent an option-shaped value. Additional assertions verify the selected home, help route and formal Clap `DisplayHelp`; product parsing is unchanged. Reviewer independently agrees the former separated `--home --zh` was not a valid named-value fixture. Targeted help selector test passed 1/1.
- Full gate attempt 2 completed with **exit 0** (collected from the owning process session). Canonical complete output: `research/just-ci.log`.

| Gate | Final result |
| --- | --- |
| CI gate self-test and contract validation | Pass |
| Rust format and Clippy (`--locked --all-targets --all-features`, warnings denied) | Pass |
| Root Rust tests | 1346 passed, 19 ignored, 0 failed |
| Root suite breakdown | Library 1034; API 3; architecture 12; CLI 74; query 9; remote 8; store 2; sync 163; TUI 41 |
| Rustdoc (`--locked --no-deps`, warnings denied) | Pass |
| Dashboard JavaScript | 66 passed, 0 failed |
| Desktop frontend | 65 passed across 18 files; Node helper 4 passed |
| Desktop TypeScript and Vite production build | Pass |
| Desktop/Tauri Rust | 33 passed: 18 unit, 9 desktop integration, 6 quota |
| VitePress docs production build | Pass, 8.43s |

Post-gate verification: both Cargo.lock third-party package graphs still equal
HEAD; `git diff --check` remains clean (line-ending conversion notices only).
No further source changes were made after the reviewed GLOB fix and the main
session's help-test prerequisite corrections.

This is the repository's local `just ci` gate. It is not MSRV, cargo audit,
semver comparison, other-platform acceptance, or a native Tauri GUI claim.
Main-session native CLI/source/terminal acceptance is recorded separately in
`research/verification.md`.
