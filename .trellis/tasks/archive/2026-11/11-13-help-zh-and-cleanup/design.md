# Technical Design: Fix --help --zh & Streamline Help Output

## 1. Startup `--zh` Detection (`src/commands/entrypoint.rs`)

- Replace `chinese_help_index: Option<usize>` on `StartupSelection` with `chinese_help_indices: Vec<usize>` (keep private, preserve `pub` fields).
- In `select(command, args)`:
  - Collect every separate argument equal to `"--zh"` (before `"--"`, not consumed as a previous option's value, and not matching attached `--opt=--zh`) into `zh_indices: Vec<usize>` regardless of whether `help_route` is currently set.
  - At the end of `select`, if `selection.help && !zh_indices.is_empty()`, set `selection.chinese_help = true` and `selection.chinese_help_indices = zh_indices`.
  - Otherwise (`!selection.help`), leave `selection.chinese_help = false` and `selection.chinese_help_indices` empty so Clap rejects standalone `--zh` with `UnknownArgument` (exit code 2).
- In `run_args`:
  - Remove every index in `selection.chinese_help_indices` from `parse_args` in reverse order (`for index in selection.chinese_help_indices.into_iter().rev()`) before dispatching to `Cli::try_parse_from`.

## 2. Reserved `--locale` Visibility (`src/commands/report_args.rs`)

- Mark `ReportCommonArgs::locale` with `#[arg(short = 'l', long, hide = true, default_value = "en-US", value_parser = parse_locale)]`.
- Keep `"locale"` in `help::argument_description` and `help::constraint` so `every_command_and_argument_has_bilingual_help_and_supported_arity` remains satisfied.

## 3. Help Rendering (`src/commands/help.rs`)

### Subcommand Help (`command_help`)
- Filter visible subcommands with `.filter(|child| !child.is_hide_set() && child.get_name() != "help")`.
- Determine whether any visible positional argument exists (`command.get_positionals().any(|arg| !arg.is_hide_set())`). When false, render `"Options:\n"` / `"选项：\n"` instead of `"Arguments and options:\n"` / `"参数与选项：\n"`.
- Normalize multi-line `description` strings by trimming lines and joining non-empty lines with `' '`.
- Gate `[default: ...]` and `[possible values: ...]` metadata strictly on `arg.get_action().takes_values()`.
- Remove the duplicate `\n      {constraint}` print block inside `command_help` while keeping `pub fn constraint` for `cli_errors::parser_error`.
- Update `"help"` argument descriptions (`"Show help (add --zh for Chinese)."` / `"显示帮助（可加 --zh 临时显示中文）。"`).

### Top-Level Help (`top_level_help_with_width`, `HelpContent`, `is_top_level_help_request`)
- Remove `report_title`/`report` and `examples_title`/`examples` from `HelpContent` and `render_help`, along with `ENGLISH_REPORT_OPTIONS`, `ENGLISH_EXAMPLES`, `CHINESE_REPORT_OPTIONS`, and `CHINESE_EXAMPLES`.
- Update `usage_lines` to show `llmusage [OPTIONS] [COMMAND]`, `llmusage --help --zh`, and `llmusage help <COMMAND>`.
- Condense and reorder `ENGLISH_COMMANDS` and `CHINESE_COMMANDS` into 17 workflow-ordered rows and include `--zh` in `ENGLISH_GLOBAL_OPTIONS` and `CHINESE_GLOBAL_OPTIONS`.
- Update `is_top_level_help_request` to recognize `--zh` before or after `--help`, `-h`, or `help`.

## 4. Tests, Docs, and Specs

- `src/commands/help.rs`: update top-level help tests and add `subcommand_help_omits_boolean_noise_duplicate_constraints_and_hidden_locale`.
- `tests/cli/language.rs` & `tests/cli/reports.rs`: expand help route / `--zh` / streamlined output assertions.
- `README.md`, `README.zh-CN.md`, `docs/reference/cli.md`, `docs/zh/reference/cli.md`, and `.trellis/spec/llmusage/backend/cli-language-contracts.md`: document `--help --zh` / `-h --zh` / `help --zh`.
