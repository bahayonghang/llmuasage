# ADR 0019 — Runtime policy for local clients

Accepted for Spec #97. Version 1 is owned by #110. The document is
`<runtime>/sync-policy.json`, UTF-8 JSON, at most 1 MiB. The runtime is the
root chosen by `--home`, `LLMUSAGE_HOME` or the existing default. Both
`desktop.json` and the desktop scheduler stay separate. No SQLite schema change.

## Fields and ownership

Missing files and omitted fields keep the defaults in this table. JSON null,
duplicate keys, unknown IDs in a closed set, wrong types, invalid bounds and
versions other than the integer 1 fail closed. Keep unknown document and
section fields across edits.

| Field | Value or absence | Owner and unit of conflict |
| --- | --- | --- |
| `version` | Required integer 1 | Shared reader |
| `sources.enabled` | Unique stable parser IDs, ordered by registry at execution. Omitted means all. An empty array disables local parsing. | #110, one set |
| `sources.paths.<id>` | One absolute local directory in `{"folders":[...]}`, up to 16 for Pi and Cindy, or an OpenCode `{"file":"..."}`. Omit to discover. | #110, one parser location. All Antigravity products share the key `antigravity`. |
| `sync.recent_days` | 1–3650, omitted means unbounded | #112, single field |
| `sync.parallelism` | 1–32, omitted means auto | #112, single field |
| `ssh.hosts.<host_id>` | `{"identity":"<digest>","enabled":true}`. Missing **map** preserves all registered SSH hosts. An explicit map excludes stale, missing or disabled entries, including all hosts for an empty map. | #111, one host ID. Materialize previously active hosts on transition from legacy mode. |
| `quota.providers.<id>` | Boolean per `claude`, `kimi`, `grok`, `codex`, defaults on for existing providers | #114, one provider |
| `quota.revisions.<id>` | Monotonic unsigned 64-bit counter per provider. Missing means 0 for legacy grants. | #114, generated on actual switch changes under the policy lock |
| `quota.ttl_seconds` | 60–86400 seconds, defaults to 300 | #114, single field |

Only the host registry in SQLite authorizes registration. The identity is
the lowercase SHA-256 of the compact JSON array of host ID, label, transport,
target, command and insertion timestamp. The target, command, credentials,
watermark and usage stay out of policy. #111 must use distinct registration
identities on replacement, serialize registry changes with the worker lock,
and recheck identity before applying a change. An ordinary sync intersects
the map with registered SSH identities. Explicit single-host selection is
handled by the remote command. At admission, cap the job at matching identities in a
read-only snapshot of the host table, including when the map is absent.
After acquiring the worker lock, intersect with the current registrations.
A new or replaced registration can first participate in the next job.

## Quota grants and cache

The provider switch and its revision form one grant. Check both before
discovering credentials, continuing a request, merging or displaying.
Compare revisions on edits too. An overflow fails the save. A revoked
grant stays invalid across re-enablement. A TTL change alone preserves
the grant. Neither settings nor the visible-page policy watcher polls
provider endpoints. Invalid policy prevents all provider access.

Keep the original report and its earliest `fetched_at` for older readers.
New entries in `cache/subscription-usage.json` carry individual timestamps,
grant revisions and request start times. A legacy entry has revision 0.
A timestamp must be positive, no later than the current time, and no older
than the configured inclusive limit. Re-read policy and cache under the
writer lock before replacing the cache. Never hold this lock across HTTP.
Discard results from revoked grants and prefer newer concurrent checks.
Old clients ignore these limits. Keep them away from restricted profiles.

## Access and compatibility

Call `SharedPolicy::load` and submit only dirty `PolicyChange` values to
`save`. Writers take the separate OS lock on `sync-policy.lock`, reread,
compare each touched field with the original snapshot, validate the merged
document, then atomically replace the file. Replacement is the only commit
point. Never roll back a new policy to absence. Readers share the writer
lock when it exists. Back up an existing document before replacement and
restore it on failure, including a partial Windows replacement that moved
the original name. Validate effective roots on reset as well as selection.
Both reads and saves reject a leftover `.sync-policy.json.llmusage-pending`
marker, even when the document is absent. After a successful replacement
and marker removal, readers can observe the new grant. Report it as saved
even if the old backup is busy. Retry backup cleanup on the next save.
On conflict reload and retry.
If damaged, keep the original and restore a known-good version 1 copy.
Readers must keep history available. Never infer permission from a failed
read or share a task’s policy across profiles.

The CLI argument or explicit API field wins for that run only. An environment
path wins for that parser only and cannot enable it. Jobs keep their validated
snapshot while waiting on the worker lock. Neither report filters nor the
automatic parallelism calculation supplies an explicit value. Rebuild keeps
its existing guards and inherits no time window. Resolve conflicts between
effective input roots before scanning. Only files missing within the current
local discovery roots transition to missing. Before resetting tracked local
history, compare its input inventory with the actual replay candidates.
For OpenCode and ZCode, use the normal page reader and event converter
to check coverage of imported local event keys. A matching row ID alone is
insufficient. Use one cutoff for validation and replay, including ZCode’s
unfinished-row diagnostics. Bind each local SQLite watermark to a SHA-256 digest of its
resolved path in the existing `file_fingerprint` column. Persist the digest
only with the cursor, in the event transaction. An unknown or different
digest requires replay within the requested time window. Preserve event
deduplication, public cursor types and remote shards. Grok and
Antigravity keep their additional replay checks. The remote shard emitter
does not load local policy. Old binaries ignore this file. Do not run an old
client when its broader defaults would be unsafe.

Replay `cargo test --locked --all-features --test cli source_policy -- --test-threads=1`
with `tests/fixtures/policy/{subset,all-disabled}.json`. The public reader,
writer and ordinary sync boundary are shared by follow-up tickets. These
fixtures prescribe policy defaults. UI, scheduling, remote lifecycle and
quota network enforcement have separate acceptance in #111–#114.
