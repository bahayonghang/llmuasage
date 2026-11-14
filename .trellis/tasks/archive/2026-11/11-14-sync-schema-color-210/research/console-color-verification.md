# Console color implementation and verification

## Change boundary

Only `src/runtime/logging.rs` was changed by this implementer. Both production console initialization paths now enable ANSI only when stderr is a terminal and neither `NO_COLOR` nor `LLMUSAGE_NO_COLOR` is present. The CLI formatter uses tracing's ANSI-capable writer flag and the event's actual level to color the initial WARN/警告 tag yellow (33) and ERROR/错误 tag red (31), resetting immediately after the tag. INFO and message bodies stay plain. The pure i18n projection, complete-event stderr sink, file JSON layer, filters, rotation, and public payloads are unchanged.

Parent confirmed that `LLMUSAGE_PROGRESS` selects only the progress renderer; forcing line progress does not disable warning/error tag colors on a terminal. The runtime spec matrix will be updated by the parent accordingly.

## Regression evidence

- New test: `runtime::logging::tests::cli_console_colors_only_warning_and_error_tags_and_keeps_file_events_plain`.
- Real tracing formatter exercised in English and Chinese with writer ANSI disabled and enabled. It asserts exact tag prefixes, immediate reset, ANSI-free body/INFO, equality of styled output after stripping styles with plain output, complete trailing newline, and original structured NDJSON message/level/fields.
- Red command: `cargo test --locked --all-features --lib cli_console_colors_only_warning_and_error_tags_and_keeps_file_events_plain -- --test-threads=1`.
- Red outcome: 0 passed, 1 failed. Expected `\x1b[33m[WARN]\x1b[0m ` but actual old formatter emitted `[WARN] skipped legacy token accounting sources · sources=grok`. Log: `C:/Users/lyh/AppData/Local/rtk/tee/1794649827_cargo_test.log`.
- First attempt was blocked by a pre-existing help test import (`crate::i18n` at help.rs:804); parent fixed that prerequisite. A later assertion was corrected to use Chinese `来源`/`命令` field labels; no product adjustment was needed.
- Green command: `cargo test --locked --all-features --lib cli_console_ -- --test-threads=1`.
- Green outcome: **2 passed**, 0 failed, 1051 filtered out. This includes the existing captured-language/original-file-data regression.
- `rustfmt --edition 2024 src/runtime/logging.rs` completed.

## Remaining parent checks

Parent owns final `just ci`, production-binary rebuild and native PTY verification. Unit-test builds do not refresh `target/debug/llmusage.exe`; native smoke must use the rebuilt binary. Verify redirected stderr and both color-disable variables (including empty/0 values, since presence disables) in addition to the positive native color case. No commit/push was performed.
