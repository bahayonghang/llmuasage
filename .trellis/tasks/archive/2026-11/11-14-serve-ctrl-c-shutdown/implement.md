# Implementation plan

1. Finish `research/diagnosis.md`, including current live console facts, a valid keyboard-input reproduction, and a discarded-hypothesis audit. Verify the helper fixture can mutate an inherited parent console before modifying product code.
2. Apply the Windows-only no-console creation flag at `BrowserLaunchPlan::command`; keep the shared command arguments and non-Windows launch paths intact.
3. Add a deterministic Windows regression with a positive unisolated control. Run it red before the fix and green after, without reverting/stashing the shared worktree.
4. Add concise Ctrl+C / Ctrl+D / `--no-open` guidance to both READMEs and Dashboard docs. Avoid unrelated existing prose corrections.
5. Run focused serve supervisor and regression tests, then `just ci` for the Rust/docs change. Do not update dependencies/lockfiles or add unrelated acceptance matrices.
6. Independently review the diff, capture the Windows console keyboard acceptance and port/run-log results, then update Web server spec. Record the analogous codex-tracer browser helper as an unmodified sibling risk.

## Ownership

- Implementer: `src/commands/serve.rs`, a directly related test file and explicit test-module wiring if needed, README / README.zh-CN and `docs/dashboard/index.md` / Chinese counterpart.
- Main: task artifacts, `.trellis/spec/llmusage/backend/web-server-contracts.md`, review coordination and final report.
- Check agent: scoped review and necessary local self-fixes only; no git commits or scope expansion.

## Stop conditions

If isolation does not prevent the fixture input-mode mutation, return to diagnosis. Do not add global signal handlers, forced process exit, or terminal-mode resets to hide an unexplained failure. No manipulation of real usage data or signals to the user's live console.
