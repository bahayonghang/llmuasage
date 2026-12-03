# ADR 0017: Antigravity CLI and IDE native accounting

- Status: Accepted for implementation, 2026-09-19
- Supersedes: the token-field mapping and blanket rebuild refusal in ADR 0012

## Context

Antigravity now writes native SQLite conversation databases for both CLI and
IDE. The installed CLI 1.2.5 and IDE 2.5.5 protobuf descriptors agree with the
modern field map. Earlier llmusage fixtures incorrectly treated the model enum
as input tokens and reversed thinking and visible output. A checksum showing
that two channels sum to output did not establish their semantic names.

Native multi-attempt records also show that direct generation usage can be the
sum of all retries while sharing the first attempt's identity. Adding both
direct usage and retry rows would overcount. The upstream adapter is useful
evidence, but cannot replace independent native reconciliation.

## Decision

Keep `antigravity` for CLI and add `antigravity_ide`. Both use one passive
SQLite decoder, existing `GEMINI_CLI_HOME`, and native product directories.
Read only metadata needed for tokens, model, identity, time and attribution;
do not read transcript columns or use an RPC collector. Old/backup roots and
`.pb` files remain outside supported discovery.

ModelUsageStats maps field 2 to fresh input, 4 to cache creation, 5 to cache
read, 9 to reasoning and 10 to visible output. Field 1 is a model enum and 3
is total output. Total tokens are the sum of the five disjoint channels.
Prefer individual attempt usage when retries exist; remove generation/step
mirrors by stable identities. Preserve distinct attempts. Use typed timestamps,
never file modification times or arbitrary context-window bytes.

The original two-reader implementation resolves native product metadata before
source filtering: trajectory source 17 is CLI and 1 is treated as IDE within
that discovery scope. The standalone App also writes 1 (see below). Canonical
paths handle aliases; request identities handle copies. Replay complete product
groups, observing SQLite WAL changes. Stage reads before atomically resetting
and replacing selected groups. Incomplete input and cancellation preserve old
events and full-history cursors. A source-limited run cannot transfer an event
from another product; it requests a full family run when needed.

The corrected parser accounting version is 3 for both products. Historical
migration v21 stays pinned to literal 2. Ordinary sync preserves older usage
and requires explicit rebuild. Rebuild replaces only attributed parser rows,
retains hook-era rows, and certifies parser accounting in the same transaction.
Retained hooks remain in totals with a visible historical-semantics warning.
They are not presented as recalculated data. Bounded sync has no group reset
or full-cursor advancement.

## Consequences and limits

Product-group replay is more conservative than per-file reset, but avoids a
new persistent membership schema and makes copied-database deduplication safe.
Legacy remote host history is still refused by existing version guards; remote
full restoration is not implemented in this change. Fresh v3 remote streams
keep source and host isolation.

Positive native cache-write examples were absent from the observed sample;
the field is descriptor-proven and covered by constructed fixtures. Native
normal, empty, error, steps-only and real multi-attempt cases supply independent
oracles. Windows native acceptance and automated checks are recorded in the
Trellis task; other operating systems must not be called live-verified.

## Evidence

- `.trellis/tasks/09-19-upstream-antigravity-token-statistics/research/upstream-checkpoint.md`
- `.trellis/tasks/09-19-upstream-antigravity-token-statistics/research/native-semantic-validation.md`
- `.trellis/tasks/09-19-upstream-antigravity-token-statistics/research/sanitized-native-usage.json`
- `tests/sync/sources/antigravity.rs` and the shared parser's unit tests
- Store transaction rollback and remote accounting regression tests

## Standalone App evidence, December 2026

Google documents three product roots and the CLI's interactive import of App
history. llmusage uses `GEMINI_CLI_HOME` as a replacement for its default
`~/.gemini` base when probing all three regular conversation directories.
The upstream App was observed at its default root. Its behavior with that
override remains unverified. [Product roots](https://antigravity.google/docs/hooks#common-input-fields)
and [CLI import](https://antigravity.google/docs/cli/commands/resume/).

| Root under the base | Observed `trajectory_meta.source` | Attribution evidence and boundary |
| --- | --- | --- |
| `antigravity/conversations` | 1 (`CASCADE_CLIENT`) | The App's installed language server held a DB created during the running App process's lifetime. Its parent was the independent Antigravity App. The sampled generation and step agree on request identities and usage. |
| `antigravity-ide/conversations` | 1 | Same enum, separate IDE control. A 1 moved or copied across products needs ownership evidence. |
| `antigravity-cli/conversations` | 17 (`CLI`), 0 (`UNSPECIFIED`) | A 17 sample carries usage. Six 0 DBs had no chargeable generation or step. Zero provides no native product identity. |
| `antigravity/conversations` | 22 (`VSCODE`) | Observed in the standalone App 2.x root alongside same-day enum-1 App databases carrying identical `antigravity/builtin` and `jetski` metadata and `app_data_dir = 'antigravity'` in `conversation_summaries.db` (while `antigravity-ide` only emitted enum 1). Attributed to `antigravity_app` when discovered under the regular App root; enum 22 outside the App root remains unresolved. |
| Any root | Unknown or mixed | The path and filename locate a snapshot. Neither establishes the origin of every request within it. Preserve unresolved history pending attribution evidence. |

The [stripped SQLite row fixtures and independent expectations](../../tests/fixtures/antigravity-app-native.json)
come from Windows with App 2.36.0, CLI 1.5.20 and IDE 2.9.0 installed.
Historical control files can predate the installed binary. The live App sample
was held by that version's process. Each DB was opened with `mode=ro`,
`PRAGMA query_only=ON` and a single read transaction over `trajectory_meta`,
`gen_metadata.data` and `steps.metadata`. The live App DB had a nonempty WAL.
The comparison with the CLI index used only conversation IDs and
`app_data_dir` in memory. Exports retain fixture-local aliases, shifted typed
times rounded to seconds, public model names/enums and token fields.

To replay a sample, insert the decoded base64 values at their listed indices
in those two metadata tables, and insert its source enum into
`trajectory_meta.source`. The generation's field 1 wraps chat metadata.
Chat fields 4/17 and step fields 9/28 carry primary/retry usage, with each
retry's field 2 carrying its own usage. Sum the distinct attempts and compare
with the fixture's `expected_attempts`. For `app_live`, model enum 1535
has 18,100 fresh input, 37,091 cache read, zero cache creation, 804 thinking
and 1,171 visible output tokens. Output subtotal is 1,975 and total is 57,166.
Both metadata rows carry the same message, response and provider IDs (usage
fields 7/11/12). The event time comes from step field 8. A positive cache
creation value (usage field 4) remains descriptor-only for these samples.
The earlier [native multi-attempt samples](../../tests/fixtures/antigravity-native-usage.json)
show distinct charged retries and a direct subtotal sharing the first identity.

**Clone coverage.** A per-DB transaction scan of 458 App, 181 CLI and 81 IDE
databases compared nonempty identities from both metadata tables by field
(7/11/12), including attempts. No same-field identity matched across roots;
the scan completed for all listed files. The scans of different files were
independent snapshots. The installed CLI's offline `conversations list`
returned an empty list in a fresh profile. Native import uses the interactive
Other tab. Isolation of that UI's credentials and running backend was
unverified, so the native before-import, after-import and post-call trio is
still missing. Real identity retention, ID rewriting and the owner of an
unmatched inherited request remain open.

The fixture's `constructed_replay` models a retained-identity prefix using
the same stripped App request on both sides and one independent native CLI
request appended to the copy. Its expected totals are 57,166 App, 32,821 CLI
and 89,987 combined. Use this for a replay regression. Certifying the native
clone format requires a versioned pair from the actual import plus a distinct
post-import call.

## Three-product replay

`antigravity_app` shares the v3 native decoder and atomic writer with CLI and
IDE. Enum 1 is accepted in the regular App or IDE root, and enum 22 is accepted
in the regular App root. In the CLI root enum 1 cannot identify the original
product, and enum 22 outside the App root remains unresolved. App-root missing
or unspecified product metadata (`0`) is unresolved. A new unresolved file
produces a skipped diagnostic (resolving its safe basename locally without
adding it to tracked `source_file` membership) and keeps no completed cursor.
While it remains unresolved the family may reread unchanged inputs on the next
sync. A previously tracked owner keeps its history unless independent inputs
reproduce every attributed request and all six token values. Unknown/mixed
enums, inaccessible inputs, conflicting product evidence and inconsistent counts
retain the existing failure guards.

In a supported App-to-CLI replay, a matching native response or provider ID,
equal token channels, an enum-1 App original and an enum-17 CLI continuation
establish the inherited request's App ownership. Independent CLI attempts count
under CLI. Equal timestamps or token counts cannot establish a copy. The reader
checks old two-product cursors once after upgrade. Changing the owner of a
persisted request requires an unbounded sync selecting all three products;
the store resets the affected groups before inserting their winners together.
A provider/message ID previously used as a stored key also participates in
this transfer check when a stronger response ID becomes available.
An unfiltered ordinary sync suffices for current v3 history. Legacy accounting
and hook-era history keep their existing repair and retention rules.

Filtered CLI and IDE shard streams retain their IDs, v3 accounting and event shape. The existing protocol-2 guard rejects an unknown source in a header, so a pre-App receiver must be upgraded for an all-source stream from an App-aware sender.
