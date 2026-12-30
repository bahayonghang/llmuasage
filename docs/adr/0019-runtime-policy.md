# ADR 0019 — Runtime policy for local clients

Accepted for Spec #97. Version 1 is owned by #110. The document is
`<runtime>/sync-policy.json`, UTF-8 JSON, at most 1 MiB. The runtime is the
root chosen by `--home`, `LLMUSAGE_HOME` or the existing default. Both
`desktop.json` and the desktop scheduler stay separate. No SQLite schema change.

## Desktop schedule

The desktop owns `schedule_minutes` (0, 15, 30 or 60), `schedule_ssh` and
`schedule_pricing` (booleans) in `desktop.json`. Omitted fields mean off,
false and false. Turning off the schedule clears both grants. Older clients
may ignore these keys. Never migrate the grants into shared policy or
process-wide flags. At each tick, require a valid saved schedule matching
the window and intersect its permissions with the current shared policy
and environment. A manual job cannot grant a later tick network access.
Contention skips one interval without queuing or changing the active job.
Treat the interval and both grants as one conflict unit. A stale edit must
not restore revoked access. Pause that window until it reloads the schedule.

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

## SSH lifecycle (#111)

Read the registry locally. Connection tests run only the version probe and protocol handshake. Saving repeats both under the worker lock. Registration inserts into a fenced transaction before publishing the identity grant. A policy failure rolls back the insert. An interrupted final commit can leave only a grant for an absent registration, which cannot authorize another identity. Removal revokes the grant and retires the registration. On failure after revocation the surviving row remains disabled. Recheck the displayed identity for every edit. The first SSH edit preserves other active legacy hosts.

Only retain a digest of the label, destination and command under `retired_ssh_destination.<host_id>` in SQLite `meta` if history remains after removal. A live registration takes precedence over a retired digest. Reuse a label with retained data only for the matching destination. Both registration and public `HostStore::upsert` verify ownership and consume the digest in the same transaction as the host write. An unproven or changed destination needs another label if history remains. For a fresh destination with no history, discard orphaned token accounting and OMP split markers for that host only. Older clients bypass these checks and cannot establish ownership of ambiguous history. Start a fresh registration identity with an empty watermark and a new explicit grant. A retained error on older v25 databases makes the corresponding contact timestamp ambiguous. Only show an error-free contact or a timestamp verified by `ssh_success.<host_id>` in SQLite `meta`. A failed import keeps the last verified success.

Resolve removal by identity before waiting for the worker permit. Acquire the worker permit, policy writer and SQL transaction in that order, including for public registry removal. Recheck the identity in the fenced transaction. An explicit usage purge clears only that host's events, cursors, source accounting certificates and OMP split state in the retirement transaction. A failed policy publication rolls back the SQL changes.

Retirement also records the insertion time in `retired_ssh_added_at.<host_id>`, even for an empty registration. A low-level `HostStore::upsert` that replaces an empty destination or restores a retired one assigns a fresh insertion time and resets contact, error and watermark. It consumes the retirement metadata in the same transaction. Read back the stored registration before using its identity. For the same active SSH destination, an update with a different insertion time is a no-op. This keeps stale snapshots from restoring old contact data or overwriting subsequent progress.

Public `RemoteImporter::import` requires a persistent writer for the same database. It holds the worker permit across the stream, verifies the registration and reads its current watermark inside a short transaction before opening the transport. A removed or replaced host and an expired permit stop the import before any request. The existing 48-hour overlap still applies.

Interactive readers can use `SharedPolicy::try_load` to report a busy policy without waiting for a writer. A save stays cancellable while waiting for the policy lock. After acquisition, recheck the test inputs, validity and operation deadline within the fenced insert. Hold the policy lock through SQL commit. Enable, disable and remove operations report contention immediately.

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

For confirmed imports, recheck approved SSH identities under the worker lock
before pricing or import. A missing or replaced registration invalidates the
preview. Compare resolved local roots at parser boundaries, before dispatching
batches and before committing each local shard. Preserve each parser’s existing path spelling for history
and cursors, and pin the selected OpenCode channel. On a mismatch, stop the
job, keep committed work and require a fresh preview. These checks do not
lock the filesystem across a check and a later file open.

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
