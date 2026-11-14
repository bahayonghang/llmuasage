# Implementation Plan

1. Curate context (`implement.jsonl`, `check.jsonl`), validate, and start task `11-13-help-zh-and-cleanup`.
2. Update `src/commands/entrypoint.rs` to detect and strip `--zh` across all valid help routes while preserving rejection of standalone `--zh`.
3. Update `src/commands/report_args.rs` to hide `--locale` from generated help output.
4. Update `src/commands/help.rs` to streamline subcommand and top-level help and update unit tests.
5. Update `tests/cli/language.rs` and `tests/cli/reports.rs`.
6. Update `README.md`, `README.zh-CN.md`, `docs/reference/cli.md`, `docs/zh/reference/cli.md`, and `.trellis/spec/llmusage/backend/cli-language-contracts.md`.
7. Verify with:
   - `cargo test --locked --all-features --test cli -- --test-threads=1`
   - `cargo run --quiet -- --help --zh` and `cargo run --quiet -- daily --help --zh`
   - `python scripts/ci-rust.py`
   - `npm --prefix docs run docs:build`
8. Prepare batched commit proposal (do not commit automatically).
