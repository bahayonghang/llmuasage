# Architecture Decision Records

Local design decisions that shape how llmusage is structured. Each ADR captures one decision: context, chosen design, rejected alternatives, consequences, and verification.

ADRs are engineering records, not end-user tutorials. Start with [Architecture](../architecture/) for the current system map, then open ADRs when you need the design rationale.

## Index

- [0001 — `SourceParser` trait + `registry::registered_*` registry](./0001-source-registry-and-parser-trait)
- [0002 — `SyncShard` as commit protocol](./0002-sync-shard-as-commit-protocol)
- [0003 — `Store` façade with borrowed views](./0003-store-facade-vs-substores)
- [0004 — Schema version migration runner](./0004-schema-version-migration-runner)
- [0005 — In-memory job registry](./0005-job-registry-in-memory)
- [0006 — Source file state machine](./0006-source-file-state-machine)
- [0007 — Public `LlmusageError` surface](./0007-llmusage-error-surface)
- [0008 — Source Capability Registry and passive-reader gate](./0008-source-capability-registry)
- [0009 — Antigravity source cutover](./0009-antigravity-source-cutover)
- [0010 — Provider label dimension for usage attribution](./0010-provider-label-dimension)
- [0011 — Passive-only synchronization](./0011-passive-only-synchronization)
- [0012 — Antigravity CLI passive parser](./0012-antigravity-cli-passive-parser)
- [0013 — DeepSeek Harness passive source and zstd dependency](./0013-deepseek-harness-passive-source)
- [0014 — SSH remote-host import](./0014-ssh-remote-host-import)
- [0015 — Oh My Pi source split](./0015-omp-source-split)
- [0016 — Source-reported cost for Pi / Oh My Pi](./0016-source-reported-cost)
- [0017 — Antigravity CLI and IDE native accounting](./0017-antigravity-native-accounting)
- [0018 — Cindy passive source](./0018-cindy-passive-source)

- [0019 — Runtime policy for local clients](./0019-runtime-policy)
- [0020 — Windows GPUI native glass surface stack and preferences contract](./0020-windows-native-glass)

## Companion docs

- [`CONTEXT.md`](https://github.com/bahayonghang/llmuasage/blob/main/CONTEXT.md) — repo-level domain glossary.
- [Architecture overview](../architecture/) — current runtime, sync, query, dashboard, and migration map.
- [PRD archive](../prd/) — historical plans and audits.
