<!-- TRELLIS:START -->
# mini-trellis

This project uses mini-trellis as a memory layer. Working knowledge lives under `.trellis/`:

- `.trellis/spec/` — durable contracts (short markdown; read `index.md` first)
- `.trellis/research/` — topic inbox (`<topic>.md`; `README.md` is not a topic)
- `.trellis/workspace/` — per-developer journals

Record a session with `/mini-trellis:remember` (Claude/OpenCode), `/mini-trellis-remember` (Pi/OMP/Kiro/Antigravity/Droid), `$mini-trellis-remember` (Codex/ZCode), or the `mini-trellis-remember` skill (Cursor and DeepSeek Harness). Before proposing a design, changing existing behavior, or answering how this project does something, use the relevant project knowledge. If the current context is insufficient, check `.trellis/index.md` and open the entries that apply. Use `mini-trellis mem recall` when project documents may fill the remaining gap, or `--source history` for original dialogue. If evidence is still insufficient, try one query rewrite grounded in a project term. Stop when the evidence suffices, and skip lookup for unrelated work. Promote lasting boundaries into spec with `mini-trellis-update-spec`.

When the user confirms or corrects a project rule, save it through remember even without an explicit “remember” request, unless they ask not to save. An agreed future policy is recorded as agreed, not implemented. Also record reusable findings or a useful session/compact handoff. Questions, reviews, ordinary edits and unconfirmed proposals need no new record. New installs write notes without an automatic git commit; use `mini-trellis doctor` to check host wiring and `mini-trellis refresh --dry-run` before refreshing assets.

Keep one current rule in the document that already owns it. Preserve conditions with their rules: “when X, do not Y” must not become “never Y.” Unconfirmed scope, exceptions, and implementation choices stay open or are labeled as inference, not added to the contract.

For a confirmed update, use remember to edit the existing topic, verify the saved section once, record the journal link, and check the new entry/index row. Complete these authorized steps in the same turn without asking again between writes. Reuse returned file contents while unchanged instead of repeating reads. Journal-only success is not topic success; report partial writes accurately. New notes follow the requested or discussion language; updates preserve the document language.

For a memory-only update, reply with one short sentence using actual topic and journal Markdown links; expand for conflicts or partial writes. In a development task, include the links briefly with the requested result. Update affected README/docs/spec/research descriptions, including stale implementation status, in the same turn as the code. This maintenance needs no separate remember request or new journal entry.

When recall excerpts already answer the question with source and qualifiers, cite them and stop. Expand only missing context; do not repeat a lookup or fall back to dialogue-only `search` merely to reconfirm sufficient evidence.

Use project knowledge or supply Markdown/text exports when working with earlier ZCode, Kiro, OMP, or Antigravity conversations. To organize selected past sessions or supplied exports into project knowledge, use `mini-trellis-session-insight`, update existing documents, and preserve sources.

mini-trellis does not create or drive tasks.

Managed by mini-trellis. Edits outside this block are preserved.
<!-- TRELLIS:END -->

# Repository Guidelines

## Project Structure & Module Organization

`src/main.rs` is the CLI entrypoint and `src/lib.rs` wires shared modules. Keep subcommands in `src/commands/`, parsers in `src/parsers/`, tool adapters in `src/integrations/`, SQLite/storage code in `src/store/`, and reporting/query logic in `src/query/`. The sync engine and job registry live in `src/sync/`. SSH remote protocol and importer live in `src/remote/`. Terminal and browser UIs live in `src/tui/` and `src/web/`; static dashboard assets are under `src/web/assets/`. `desktop/` is an independent Tauri crate (`desktop/src-tauri/Cargo.toml`), not a root workspace member. Integration tests live under `tests/<domain>/` and are discovered only through eight explicit Cargo targets. VitePress docs live in `docs/` with Chinese pages in `docs/zh/`. Treat `ref/` as upstream/reference code.

## Build, Test, and Development Commands

- `cargo run -- <command>`: run the CLI locally, e.g. `cargo run -- sync` or `cargo run -- serve`.
- Ordinary `llmusage sync` skips legacy token-accounting sources, keeps that source's history, and warns (repair is explicit `llmusage sync --rebuild --source <source>`), unless the user accepts loss for `antigravity` or `antigravity_ide` on a sync whose stdin, stdout, and stderr are all terminals and which passes neither `--json-events`, `--rebuild`, nor `--recent-days`.
- `just serve`: start the local web dashboard.
- `just tdev`: start the Tauri desktop development shell (`desktop-dev`).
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
| Desktop | `desktop/` | `just desktop-check` |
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
