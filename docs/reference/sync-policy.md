# Shared sync settings

Open **Settings → Data sources** in the Windows app. Search for a tool with **Ctrl+F**. Use **Check paths** to test whether the app can open the expected directory or file and to check for protected legacy history. A directory can be readable even when it has no usage. Monitor-only tools have no parser and cannot be selected.

Changes save automatically. The next ordinary CLI sync, **Sync** on Windows, **x** in the terminal dashboard and **Sync** on the local web dashboard all use the same settings when pointed at the same runtime directory. Running jobs keep their original selection. Filters change reports only. Disabling a source preserves its records and cursors. A new location changes discovery for future imports. It leaves login, quota and third-party settings alone.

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

Windows **Settings → Quota** and the terminal **Usage** panel share this profile. Claude, Kimi, Grok Build and Codex start enabled. Each switch controls credential discovery, network requests and whether a reading can appear. Viewing settings never checks credentials.

Both clients recheck the policy before showing a result or revealing an address. When the terminal is busy, **Usage** can briefly hide a pending result while it checks permissions again. This does not send another request to the provider. If you disable a provider in another client, an open page removes its existing readings and hides any revealed address at the next background policy check. A late response cannot restore them. If you turn the provider back on while Quota is open, choose **Refresh** or press `r` in **Usage** to check again. Reopening the page also checks newly enabled providers. Each reading keeps its own source and update time. Leaving the page hides addresses.

Choose 1, 5, 10 or 30 minutes, 1 hour or 24 hours. **Restore default** resets just the lifetime to 5 minutes. Selecting the current lifetime again leaves the policy file untouched. The shared `quota.ttl_seconds` accepts whole seconds from 60 through 86400. An age equal to the limit is a hit. Future, invalid and older timestamps miss. `quota.providers` uses boolean keys `claude`, `kimi`, `grok` and `codex`. Use the switches to update the corresponding `quota.revisions` counters safely.

After a conflicting edit, reload before changing the same field. A damaged policy blocks checks until repaired. Older binaries ignore the switches. Before rolling back, close both clients and keep the private cache outside the profile. Avoid opening quota in an older client if any provider must remain disabled.

## Overrides and recovery

`llmusage sync --source codex` selects only Codex for this run even if disabled. `--recent-days` and `--parallelism` override only those fields. With no saved values, the window is unbounded and parallelism is automatic. A saved window also prevents interactive loss confirmation. An explicit `--rebuild` keeps its own scope and existing [recovery safeguards](../guide/first-sync#rebuild-safely). Restore the original files and verify the selected location before repair.

If saving fails, reload and check for overlapping locations, concurrent edits or missing write permission. For damaged or unsupported JSON, preserve the original, restore a known-good UTF-8 version 1 copy and reload. Ordinary jobs stop on a read error. Existing reports remain available. Removing the file restores the broader defaults. Keep this file private because it can contain local paths. Never add credentials.

If a previous save left a `.sync-policy.json.llmusage-pending` marker, close all clients and back up the runtime directory. Verify or restore the intended version 1 policy before moving that marker to the backup. Reopen settings and check the scope before syncing.
