# 修复 --help --zh 并精简 help 输出

## Goal

Fix `--zh` across all `--help` / `-h` / `help` invocations and remove redundant sections and noise from both top-level and subcommand help output.

## Root Cause

`src/commands/entrypoint.rs::select` only recognized `--zh` when `help_route` was `true` (`help` subcommand), leaving `--help --zh`, `--zh --help`, `-h --zh`, and `<COMMAND> --help --zh` unhandled. As a result, `selection.chinese_help` stayed `false` and `--zh` remained in `parse_args`, causing Clap to short-circuit on `--help` in English (or reject `--zh --help` with `UnknownArgument`).

## Requirements

1. Support `--zh` as a one-off Chinese override on every help route (`--help --zh`, `--zh --help`, `-h --zh`, `--zh -h`, `help --zh`, `--zh help`, `<COMMAND> --help --zh`, `help <COMMAND> --zh`) without writing preferences or failing on valid help commands.
2. Keep standalone `--zh` without any help route rejected by Clap (`UnknownArgument`, exit code 2), and do not strip `--zh` when it appears after `--` or attached to an option value (`--opt=--zh`).
3. Optimize top-level help:
   - Remove `Report options:` / `报表参数：` and `Examples:` / `示例：` redundant tables.
   - Add `--zh` to `Global options:` / `全局参数：`.
   - Condense and reorder `Common commands:` / `常用命令：` into 17 workflow-ordered rows within `<= 80` EN / `<= 70` ZH display widths.
   - Preserve `v1.2.0` public semver signatures (`HelpLanguage`, `top_level_help`, `is_top_level_help_request`).
4. Optimize subcommand help:
   - Hide reserved `--locale` (`#[arg(..., hide = true)]`) from help while keeping bilingual `argument_description` and `constraint` support.
   - Do not print `[default: false] [possible values: true, false]` on non-value boolean flags (`!arg.get_action().takes_values()`).
   - Remove duplicate `constraint(...)` line from `command_help` while keeping `pub fn constraint` for `cli_errors::parser_error`.
   - Filter Clap's auto-generated `help` subcommand from `Commands:` / `子命令：` lists.
   - Normalize multi-line descriptions onto single clean lines.
   - Use `Options:` / `选项：` instead of `Arguments and options:` / `参数与选项：` when there are no visible positional arguments.
   - Provide clean bilingual `-h, --help` descriptions without Clap's `see more with '--help'` boilerplate.
5. Update `README.md`, `README.zh-CN.md`, `docs/reference/cli.md`, `docs/zh/reference/cli.md`, `.trellis/spec/llmusage/backend/cli-language-contracts.md`, unit tests, and CLI integration tests.

## Acceptance Criteria

- [ ] `llmusage --help --zh`, `--zh --help`, `-h --zh`, `help --zh`, `<COMMAND> --help --zh`, and `help <COMMAND> --zh` render Simplified Chinese help and exit 0 without modifying settings.
- [ ] Standalone `llmusage --zh` (no help route) fails with exit code 2 (`UnknownArgument`).
- [ ] Top-level help excludes `Report options:` / `报表参数：` and `Examples:` / `示例：`, lists `--zh` in global options, and keeps line widths within `<= 80` (EN) and `<= 70` (ZH).
- [ ] Subcommand help excludes `--locale`, boolean `[default: false]` / `[possible values: true, false]`, duplicate constraints, and auto-generated `help` subcommand entries.
- [ ] `cargo test --locked --all-features --test cli -- --test-threads=1`, `python scripts/ci-rust.py`, and `npm --prefix docs run docs:build` pass.
