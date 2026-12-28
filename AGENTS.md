<!-- TRELLIS:START -->
# mini-trellis

Use relevant project knowledge before proposing a design, changing behavior or explaining how the project works. When the current context leaves a gap, open the relevant entry in `.trellis/index.md` or use `mini-trellis-session-insight` for project documents and earlier decisions. Check the source's conditions against the current task. Handle ordinary requests directly.

When the user confirms or corrects a project rule, save it once in the document that owns it unless asked not to save. Use `mini-trellis-remember` (`/mini-trellis:remember` in Claude Code and OpenCode) for ordinary knowledge and project descriptions. Use `mini-trellis-update-spec` for durable contracts and their indexes. Keep conditions, source and implementation status together. Update affected descriptions when behavior changes. Keep task-only decisions and progress in the original plan. A journal entry is optional even with an older guide. Record one on request or for a milestone or handoff worth finding by date. Work with no new knowledge needs no research or journal entry.

Use `mini-trellis-plan` to create a mini task (使用 mini 创建任务) or design a plan. Revise an existing plan at its original path. Use `mini-trellis-task` to find a plan, check its status, or carry out authorized work. A request to find or check a task is read-only.

When the user confirms a choice or changes a plan's scope, update the original plan with the decision and its authorization limits. Verify that each affected request can be followed by name or ID to its work, status and acceptance check. If implementation is also requested, save the decision before or with the first implementation edit and continue within the agreed scope.

Managed by mini-trellis. Edits outside this block are preserved.
<!-- TRELLIS:END -->

# Repository Guidelines

## Project Structure & Module Organization

`src/main.rs` is the CLI entrypoint and `src/lib.rs` wires shared modules. Keep subcommands in `src/commands/`, parsers in `src/parsers/`, tool adapters in `src/integrations/`, SQLite/storage code in `src/store/`, and reporting/query logic in `src/query/`. The sync engine and job registry live in `src/sync/`. SSH remote protocol and importer live in `src/remote/`. Terminal and browser UIs live in `src/tui/` and `src/web/`; static dashboard assets are under `src/web/assets/`. The Windows GPUI client is a separate crate at `desktop/native/Cargo.toml`. Keep its toolchain and lock independent from the root; use the shared library directly. Integration tests live under `tests/<domain>/` and are discovered only through eight explicit Cargo targets. VitePress docs live in `docs/` with Chinese pages in `docs/zh/`. Treat `ref/` as upstream/reference code.

## Build, Test, and Development Commands

- `cargo run -- <command>`: run the CLI locally, e.g. `cargo run -- sync` or `cargo run -- serve`.
- Ordinary `llmusage sync` skips legacy token-accounting sources, keeps that source's history, and warns (repair is explicit `llmusage sync --rebuild --source <source>`), unless the user accepts loss for `antigravity` or `antigravity_ide` on a sync whose stdin, stdout, and stderr are all terminals and which has no `--json-events`, no `--rebuild` and no effective recent-day window. Check the effective value in both the CLI and the engine. Either `--recent-days` or `sync.recent_days` disables this prompt. Explicit `--rebuild` does not inherit `sync.recent_days`.
- `just serve`: start the local web dashboard.
- `just tdev`: run the Windows GPUI client (`desktop-dev`, Rust 1.100.1).
- `just desktop-build`: build the unsigned x64 NSIS package without installing it. Requires Python 3.11+ and Unicode `makensis` on PATH or in `MAKENSIS`.
- `just tinstall`: build the unsigned Windows NSIS installer and run it.
- `just docs`: run the VitePress docs dev server.
- `just build`: build the release binary and production docs.
- `just ci`: full local gate. The recipe does not run `cargo update` and does not rewrite lockfiles:
  `python scripts/check-ci-gate.py --self-test`,
  `python scripts/check-ci-gate.py`,
  `python scripts/ci-rust.py`,
  `node scripts/ci-js.mjs`,
  `just desktop-check`,
  `npm --prefix docs run docs:build`.
  `just ci` is not MSRV, `cargo audit`, or `cargo semver-checks`.
- Semver is a dedicated CI job: `cargo semver-checks --baseline-rev v1.2.0`. Do not pass `--locked` to that tool.
- `just install`: install the CLI from this checkout.

## Commands by change surface

Pick the smallest gate that covers the files you changed:

| Surface | Typical paths | Command |
| --- | --- | --- |
| Root Rust | `src/`, `tests/`, `Cargo.toml`, `Cargo.lock` | `python scripts/ci-rust.py`. For one domain: `cargo test --locked --all-features --test <target> -- --test-threads=1` |
| Dashboard JS | `src/web/assets/`, `scripts/tests/`, `scripts/*.mjs` | `node scripts/ci-js.mjs` |
| Desktop | `desktop/native/` | `just desktop-check` |
| Docs | `docs/` | `npm --prefix docs run docs:build` |
| Cross-surface | more than one row above | `just ci` |

The eight Cargo test targets are `api`, `architecture_dependencies`, `cli`, `query`, `remote`, `store`, `sync`, and `tui`.

## Coding Style & Naming Conventions

Use Rust 2024 and keep code `cargo fmt` clean. Follow standard Rust naming: `snake_case` for files, modules, and functions; `PascalCase` for types; `SCREAMING_SNAKE_CASE` for constants. Keep command modules aligned with command names, such as `src/commands/sync.rs`. Use short kebab-case names for docs pages, e.g. `getting-started.md`.

## Testing Guidelines

`Cargo.toml` sets `autotests = false`. Add focused integration tests under `tests/<domain>/` for command, parser, store, remote, query, and report behavior. The eight explicit targets are `api`, `architecture_dependencies`, `cli`, `query`, `remote`, `store`, `sync`, and `tui`. Prefer names that describe the surface, such as `accounting.rs` or `local_flow.rs`. Use `tempfile` for isolated homes, fixtures, and SQLite state. Run `cargo test --locked --all-features -- --test-threads=1` to match CI ordering; run targeted tests before `just ci`.

## Commit & Pull Request Guidelines

Recent history uses Conventional Commits with scopes, emoji, and often Chinese text, e.g. `feat(看板): [AI] ✨ ...` or `docs(文档): [AI] 📝 ...`. Keep commits narrow and grouped by feature or surface. PRs should include a summary, affected commands/docs paths, linked issues when available, validation output, and screenshots for dashboard or docs UI changes. When CLI behavior changes, update `README.md`, `README.zh-CN.md`, and matching docs pages.

## Security & Generated Files

Do not commit local usage data, SQLite databases, or copied user config from `~/.llmusage/`. Be careful with rebuild/reset paths and document destructive behavior. Do not hand-edit generated or dependency directories: `target/`, `docs/node_modules/`, `docs/.vitepress/cache/`, or `docs/.vitepress/dist/`. Local Trellis copies under `.agents/`, `.claude/`, `.codex/`, `.grok/`, `.kimi-code/`, and `.omp/` are gitignored; the versioned harness contract is `AGENTS.md` plus [`docs/agents/harness-contracts.md`](docs/agents/harness-contracts.md).

## Agent-Specific Notes

Before non-trivial domain changes, read `docs/agents/domain.md` and relevant ADRs in `docs/adr/`. For passive parser/source work, follow `docs/agents/passive-parser-onboarding.md` and update `docs/agents/passive-source-candidates.md` when appropriate.

Harness file discovery, hook fallback, read-only vs implementation boundary, and delegation examples: [`docs/agents/harness-contracts.md`](docs/agents/harness-contracts.md). `CLAUDE.md` is a single `@AGENTS.md` import. Do not copy a second rule set.

## Agent skills

### Issue tracker

Issues and specs are tracked in GitHub Issues for `bahayonghang/llmuasage` via `gh`. See `docs/agents/issue-tracker.md`.

### Triage labels

Default five-role triage vocabulary (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`). See `docs/agents/triage-labels.md`.

### Domain docs

Single-context layout (`GLOSSARY.md` and `docs/adr/` at the repo root). See `docs/agents/domain.md`.

