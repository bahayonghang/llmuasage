# Shared sync settings

Open **Settings → Data & Sync → Local sync sources** in the Windows app. Search for a tool with **Ctrl+F**. Use **Check paths** to test whether the app can open the expected directory or file and to check for protected legacy history. A directory can be readable even when it has no usage. Monitor-only tools have no parser and cannot be selected.

Source selections save automatically. The next ordinary CLI sync, **Sync** on Windows, **x** in the terminal dashboard and **Sync** on the local web dashboard all use the same settings when pointed at the same runtime directory. Running jobs keep their original selection. Filters change reports only. Disabling a source preserves its records and cursors. A new location changes discovery for future imports. It leaves login, quota and third-party settings alone.

## Set the import window

In **Settings → Data & Sync → Sync window and concurrency**, enter a whole number from 1 to 3650 in **Recent days** and 1 to 32 in **Concurrency**, then select **Save**. A blank field restores all time or automatic concurrency. Search for “parallelism” with **Ctrl+F**. If settings are busy, wait for the other client to finish, then select **Reload**. No edit stays queued. If another client changed the same field, reload and review the new value before editing again. Restore a valid version 1 copy if the policy is damaged.

For example, save 7 days and 2 workers. A report filtered to one model today still syncs seven rolling UTC days from the enabled local sources. SSH imports use each host’s watermark. **Refresh** and the automatic statistics timer only read stored usage.

On Windows, **Sync** shows the effective scope before any import. Review the local parsers, UTC window, concurrency, SSH hosts and whether prices may refresh online. **Back** dismisses the preview. With no targets there is no **Start sync** button. Recheck the preview if inputs or permissions change. After starting, edits apply to the next task.

On the **Status** page, local counts show how many records were found and added. Remote counts show completed hosts and the records those hosts reported before local deduplication. The stored count covers the whole database. If a host in the preview was removed or replaced while waiting, review the new scope and confirm again. If a parser could not read some records, check the partial result before retrying.

When only remote hosts run and every host fails before committing a shard, the status shows **Sync error**. Check host diagnostics and retry. If some hosts fail but others finish, or a failing host committed a shard, **Partial success** reports the work retained. A shard can update the file inventory without adding records.

If a confirmed directory points elsewhere or a missing input appears while the job waits, sync stops when it detects the change. Previously committed records stay in the report. Check **Settings → Data & Sync → Local sync sources** and review the new scope. If you are editing settings or filters, finish the edit and choose **Retry sync** to reopen the preview. Only **Start sync** authorizes another import.

## Schedule imports on Windows

Open **Settings → Data & Sync → Scheduled sync** and choose 15, 30 or 60 minutes. The default is off. The first run waits a full interval, including after reopening the app or changing the interval. This page shows the next run and the last result. Closing the window stops the timer and cancels any active sync. The app does not create a Windows task or catch up on missed runs.

Each run reads the current sources, locations, time window and concurrency from the same profile. It ignores report filters. By default it stays offline, even after a manual online sync. Allow SSH to include only enabled registrations. Allow online price updates separately. `LLMUSAGE_PRICING_REFRESH=off` still prevents price requests. A scheduled sync never queries quota providers.

A running job or a competing writer makes the app skip that interval, not queue a retry. Check the reason in **Schedule**. Use the same sync control to cancel a scheduled job as a manual one. If the app cannot read the settings, repair them before the next run.

If another window changes the schedule, this window pauses instead of overwriting its permissions. Choose **Read again**, check both network permissions, then retry the interval change.

## Cancel and retry

Choose **Cancel** on any report. **Stopping** means the request has reached the workbench. The job can interrupt a pending price download or stop its local SSH process. Active readers may need time to finish. Wait for the final result before retrying. After **Sync cancelled**, choose **Resume** to review the scope of a new job.

Cancellation keeps committed records. An interrupted SSH stream does not advance its watermark. A host with a trusted accounting version can replay those records without duplicates. If the first import stops after writing rows but before certification, the next run may skip that source to protect its history. Check the host diagnostics before retrying. Do not clear the history or edit the accounting version.

## Select a profile

The CLI uses `--home`, then `LLMUSAGE_HOME`, then `~/.llmusage`. Use the same `LLMUSAGE_HOME` when starting the Windows app. The policy lives in `sync-policy.json` under that directory, separate from `desktop.json` and the usage database. Earlier applications ignore it and can use a broader scope. Upgrade each client before depending on a restriction.

With no policy, all registered parsers participate. This example selects two local parsers and disables SSH pulls.

```json
{
  "version": 1,
  "sources": { "enabled": ["codex", "claude"] },
  "ssh": { "hosts": {} }
}
```

An empty `sources.enabled` array disables **local scans**. SSH is independent. Omitting `ssh.hosts` retains the existing behavior of contacting registered hosts. An explicit map requires matching enabled registrations. A queued job can only contact identities already allowed when it was submitted and still registered when it starts. SQLite owns registration and watermarks. For all fields, bounds and identity checks see [ADR 0019](../adr/0019-runtime-policy).

## Manage SSH hosts

In Windows **Settings → Data & Sync → SSH hosts**, enter a unique label and an SSH alias or `user@host`. Keep passwords and private keys out of both fields. The system SSH client needs working non-interactive authentication, a trusted host key, and a compatible remote installation. Configure those separately. Opening Settings and searching only read local state.

**Test connection** checks the remote version and shard protocol. It leaves registrations, policy, watermarks and usage untouched. Editing either field invalidates the result. **Save host** checks the connection again before registering and enabling it. If a sync is running, wait for it to finish, reload and retry. Reload after an external edit. If another client is saving settings, reload when it finishes. You can cancel a check or a pending save. A successful test expires after five minutes. Each connection attempt has a 20-second limit.

If Settings reports **Saved** and asks you to reload, the change has already taken effect. Choose **Reload** to see the current list. This reads local data without repeating the write or contacting the host.

Disable a host to skip it in future bulk imports. Confirm **Remove** to forget it while retaining history. Use another label for a changed target or a label with unverifiable history. Registering the same destination again starts with a fresh grant and an empty watermark. Replayed events still deduplicate by host and source. A missing last successful contact means that no success can be verified. Earlier clients also timestamped failures.

After rolling back to an older client, use a new label for any host whose history you cannot verify. Older clients can change registrations without checking who owns the data. When no history remains, a new registration discards stale accounting markers for that label. If an import stops partway through, the previous host’s markers cannot certify the partial data.

## Change a location

Choose **Folder** or, for OpenCode, **File**. Press **Esc** in the Windows picker to cancel without saving. Settings show only the selection type or count.

For Pi and Cindy, choose **Add folder** once per session directory. The app numbers folders in the order you add them. When you have two or more folders, **Remove folder 2** removes only the second one. The remaining folders are renumbered. **Use default** clears all saved paths for that source and restores automatic discovery.

Select absolute local paths without overlapping directories. A supported nonempty environment override takes precedence for its parser, followed by a saved location, then automatic discovery. A path never enables a source. Keep the resulting input directories distinct, including disabled tools and directory aliases. Using defaults also checks for overlap before saving. Changing directories preserves old history and file cursors.

When you switch OpenCode or ZCode databases, sync rereads the selected window and skips events already imported. The same check runs once for a cursor saved before database paths were tracked. A rebuild can be refused if an old event cannot be reproduced, even if a message with the same ID remains. A rebuild with an explicit `--recent-days` checks whether its window covers the stored OpenCode and ZCode events. For a full repair, omit that option.

| Parser ID | Select | Process override |
| --- | --- | --- |
| `codex`, `kimi_code`, `grok`, `deepseek_harness` | Tool home containing `sessions` | `CODEX_HOME`, `KIMI_CODE_HOME`, `GROK_HOME`, `DSH_HOME` respectively |
| `claude` | Projects directory | None |
| `pi`, `cindy` | One to 16 session directories | `PI_AGENT_DIR` or `LLMUSAGE_CINDY_SESSION_DIRS`, comma-separated |
| `omp` | Sessions directory | None |
| `opencode` | Storage directory or one SQLite file | `OPENCODE_DB` first, then `OPENCODE_HOME` |
| `zcode` | Home containing `cli/db/db.sqlite` | `ZCODE_HOME` |
| `antigravity`, `antigravity_ide`, `antigravity_app` | One shared Gemini home under the `antigravity` key, with individual switches | `GEMINI_CLI_HOME` |

## Quota

Windows **Settings → General → Quota providers and cache** and the terminal **Usage** panel share this profile. Claude, Kimi, Grok Build and Codex start enabled. Each switch controls credential discovery, network requests and whether a reading can appear. Viewing settings never checks credentials.

Both clients recheck the policy before showing a result or revealing an address. When the terminal is busy, **Usage** can briefly hide a pending result while it checks permissions again. This does not send another request to the provider. If you disable a provider in another client, an open page removes its existing readings and hides any revealed address at the next background policy check. A late response cannot restore them. If you turn the provider back on while Quota is open, choose **Refresh** or press `r` in **Usage** to check again. Reopening the page also checks newly enabled providers. Each reading keeps its own source and update time. Leaving the page hides addresses.

Choose 1, 5, 10 or 30 minutes, 1 hour or 24 hours. **Restore default** resets just the lifetime to 5 minutes. Selecting the current lifetime again leaves the policy file untouched. The shared `quota.ttl_seconds` accepts whole seconds from 60 through 86400. An age equal to the limit is a hit. Future, invalid and older timestamps miss. `quota.providers` uses boolean keys `claude`, `kimi`, `grok` and `codex`. Use the switches to update the corresponding `quota.revisions` counters safely.

After a conflicting edit, reload before changing the same field. A damaged policy blocks checks until repaired. Older binaries ignore the switches. Before rolling back, close both clients and keep the private cache outside the profile. Avoid opening quota in an older client if any provider must remain disabled.

## Overrides and recovery

`llmusage sync --source codex` selects only Codex for this run even if disabled. `--recent-days` and `--parallelism` override only those fields. With no saved values, the window is unbounded and parallelism is automatic. A saved window also prevents interactive loss confirmation. An explicit `--rebuild` keeps its own scope and existing [recovery safeguards](../guide/first-sync#rebuild-safely). Restore the original files and verify the selected location before repair.

If saving fails, reload and check for overlapping locations, concurrent edits or missing write permission. For damaged or unsupported JSON, preserve the original, restore a known-good UTF-8 version 1 copy and reload. Ordinary jobs stop on a read error. Existing reports remain available. Removing the file restores the broader defaults. Keep this file private because it can contain local paths. Never add credentials.

If a previous save left a `.sync-policy.json.llmusage-pending` marker, close all clients and back up the runtime directory. Verify or restore the intended version 1 policy before moving that marker to the backup. Reopen settings and check the scope before syncing.
