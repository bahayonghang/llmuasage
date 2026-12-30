# Install and initialize

## Install from the repository

```powershell
just install
```

`just install` installs only the CLI from the current checkout with Rust 1.97.0 and the root lockfile. For the native app, see [Windows desktop](#windows-desktop).

For development without installation, use `cargo run --`:

```powershell
cargo run -- --help
cargo run -- sync --source codex
```

## Windows desktop

The GPUI app targets Windows 10 22H2 x64 and Windows 11 x64. It needs neither a separate CLI installation nor WebView2. The [core checks](../reports/spec-77/candidate.md) ran the client extracted from an unsigned installer on Windows 11 x64 only. They did not verify Windows 10, installation, registration, upgrade, downgrade, uninstall, foreground focus or the full performance matrix.

### Build from source

Use `just`, rustup with the `x86_64-pc-windows-msvc` host, Visual Studio C++ build tools and the Windows SDK. Include CMake for native dependencies. From the repository root:

```powershell
rustup toolchain install 1.100.1-x86_64-pc-windows-msvc --component rustfmt --component clippy
just desktop-check
just desktop-dev
```

`just desktop-check` (alias `just desktop-test`) checks formatting and runs Clippy and tests. `just desktop-dev` (alias `just tdev`) runs the app without installing it. These recipes select Rust 1.100.1 and use the separate `desktop/native/Cargo.lock`. There is no desktop Node.js or npm step.

For packaging, make Python 3.11+ available as `python`. Put the Unicode NSIS 3.11 compiler `makensis.exe` on `PATH` or set `MAKENSIS` to its absolute path. Choose one command:

| Command | What it does |
| --- | --- |
| `just desktop-build` | Build the locked Release binary and write the NSIS installer. Do not run it. |
| `just tinstall` | Build the same package, launch only the installer just built, wait and return its exit status. This changes Windows installation state if you proceed. |

By default the installer is `desktop/native/target/release/bundle/nsis/llmusage_<version>_x64-native.exe`. If set, `CARGO_TARGET_DIR` replaces `desktop/native/target`. The installer and client are unsigned. SmartScreen may warn or block execution. Verify the source and the package hash against a trusted build record. Do not disable protection to run it.

### Upgrade, roll back or remove the app

Finish or cancel any pending CSV export before closing the app. Temporary drill-downs and previews last only for the current window. Earlier desktop versions can open Save As directly, using the same six-section CSV format.

1. Keep the previous installer and its trusted SHA-256. The old `x64-setup.exe` and new `x64-native.exe` packages can have the same version. Compare hashes, not just version numbers. See the [package comparison](../reports/spec-77/package.md) for the specific builds tested.
2. Close the desktop app before replacing it. The current-user installer expects `llmusage` (`com.bahayonghang.llmusage`), `llmusage-desktop.exe` and the existing location recorded under `HKCU\Software\bahayonghang\llmusage`. A fresh install defaults to `%LOCALAPPDATA%\llmusage`. If registration or location is unexpected, stop and repair with the original installer rather than deleting files or registry keys.
3. Use the same runtime root before and after the change: `LLMUSAGE_HOME` or `%USERPROFILE%\.llmusage`. A CLI `--home` flag does not configure the app. Keep `llmusage.db`, `desktop.json` and `sync-policy.json`. Switching clients needs no rebuild. A newer unsupported database blocks writes, and damaged preferences are reported and preserved.
4. To roll back, close the new client and reinstall the verified previous package in place, keeping user data. The older client requires WebView2. Reopen the same profile and check recent imports and preferences. Do not restore a pre-upgrade database over newer usage. The [client round trip](../reports/spec-77/package.md) tested direct readback of new records and preferences, not an installed downgrade.

Before downgrading, back up [shared sync settings](../reference/sync-policy) with the runtime directory. An older client can ignore `sync-policy.json`, scan disabled sources, use automatic locations or contact all registered SSH hosts. Keep imports off on the older version if that scope is unsafe. On returning to a compatible client, verify the saved sources, paths and SSH selection (`llmusage remote list`) before starting a job. An old grant cannot enable a newly registered host with the same label. If the policy is damaged, preserve it and restore a known-good version 1 copy. Removing the file restores the broader defaults.

For this workbench update, the database stays at schema version 25. A compatible v25 client can read imports made after the update directly. Keep the current database, including those imports. This does not make older clients honor the current quota policy. If you have disabled a provider, avoid opening quota views or refreshing quotas in an older client that ignores the policy.

Desktop appearance remains independent of CLI preferences. The app keeps `theme` readable by older clients as `light` or `dark`. Selecting **System** also stores that value in `follow_system_theme`. An older client that preserves unknown fields can change only the language without disabling System. Changing the old theme to the opposite value selects that explicit theme on return. Choose System again to follow Windows.

The Windows app stores the local family name in `font_family`, body size in `text_size` (integer pixels from 12 to 18), app scale in `ui_scale` (integer percent from 80 to 150) and spacing in `density` (`compact`, `standard` or `relaxed`). Older profiles without those keys use Segoe UI, 14 px, 100% and standard spacing. A missing font uses a temporary substitute. Keep the saved name if you plan to reinstall the font. Older versions that preserve unknown fields can ignore these keys during rollback.

A failed save applies only to the current session. Restore write access and select **Retry saving** in Settings. A damaged file stays read-only. Keep a backup, repair `desktop.json`, then select **Read again**. Only a valid file restores saving. The current report scope and unsaved filter draft remain in place.

Older profiles have no [scheduled imports](../reference/sync-policy#schedule-imports-on-windows). The Windows app saves the interval and both network permissions in `desktop.json`, not in the shared policy. A schedule that does not match the saved settings cannot run. Before downgrading, turn it off and confirm the save. Older versions may preserve these fields without showing them. Check the schedule and both permissions when you return. No database rebuild is needed.

**Filters** (`Ctrl+F`) shows the applied report scope and a separate draft. **Today** follows the report time zone, so it can be shorter or longer than 24 hours when daylight saving changes. **Last 24 h** covers exactly 24 hours ending at the report cutoff. **Custom** takes inclusive `YYYY-MM-DD` dates. Enter `local`, `UTC` or an IANA name such as `America/New_York`.

In search, press `Ctrl+A`, then `Backspace` to restore the full list. Press `↓` to enter the list, then `Home` or `End` to reach the first or last match. Press `Enter` to choose it. Use the ID to distinguish projects with the same name. History remains available for disabled sources and removed hosts. **Clear filters** resets the draft. **Apply** changes the report. Filtering leaves statistics refresh settings unchanged and never starts a sync.

For removal, use Windows **Installed apps** or `uninstall.exe` in the program directory. The uninstaller targets the program, its shortcuts and registration, not the runtime root. `llmusage uninstall` cleans up legacy CLI integrations. **Do not use `--purge`** to remove or replace the desktop app: it deletes the runtime root.

Open the [desktop dashboard](../dashboard/#desktop-app) to view usage or start a sync. The update command below applies to the CLI only.

## Update an installed copy

The self-update command uses Git plus the local Rust/Cargo toolchain to resolve,
build, and install an official update target:

```powershell
llmusage update --check
llmusage update
llmusage update dev
```

The default `main` channel means the highest stable semantic-version release
tag. llmusage resolves the tag and commit from the official repository, shows
both with the exact install command, and asks for confirmation. It resolves the
target again after confirmation and stops if the target changed. The stable
install pins the displayed immutable commit:

```powershell
cargo install --git https://github.com/bahayonghang/llmuasage llmusage --rev <resolved-sha> --locked --force
```

`--check` / `-c` contacts the official repository to resolve refs and stops
after the preview; it never starts Cargo. Use `dev` only when you intentionally
want unreleased changes. The preview shows the current dev commit, but Cargo
still follows the mutable `dev` branch, which may change or fail to build.

## Initialize llmusage

```powershell
llmusage init
```

`init` is a local setup command. It prepares the runtime root and bootstraps the database. It does not write third-party configuration.

## Passive sources

| Source | Parsed local data | Status |
| --- | --- | --- |
| Codex | OpenAI Codex rollout/session JSONL | Passive parser |
| Claude | Claude Code project JSONL | Passive parser |
| OpenCode | OpenCode local SQLite usage database | Passive parser |
| Kimi Code | Turn-scoped `usage.record` rows | Passive parser |
| Pi | Session JSONL under `~/.pi/agent/sessions` or `PI_AGENT_DIR` | Passive parser |
| Oh My Pi | Session JSONL under `~/.omp/agent/sessions` | Passive parser |
| Cindy | Pi-format JSONL under official `Cindy` and `CindyGlobal` `pi-agent-home/sessions` | Passive parser (`cindy`) |
| Grok Build | Direct session sidecars | Passive parser (`precise`, `unpriced`) |
| Antigravity CLI / IDE | `~/.gemini/antigravity-cli/conversations/*.db` / `~/.gemini/antigravity-ide/conversations/*.db` (`GEMINI_CLI_HOME` overrides `.gemini`) | Separate `antigravity` / `antigravity_ide` passive readers; hook history retained |
| Antigravity App | `~/.gemini/antigravity/conversations/*.db` | Separate `antigravity_app` source for verified native requests. |
| ZCode | `cli/db/db.sqlite` `model_usage` completed rows | Passive parser |
| DeepSeek Harness | `sessions/**/session.jsonl(.zstd)` | Passive parser |

The Google local CLI source id remains `antigravity`; `gemini` is not accepted as a source id. Machines upgraded from hook-enabled releases should run `llmusage uninstall` once. Cleanup removes only llmusage-owned legacy commands/plugins/wrappers, preserves sibling user configuration and historical backups, and leaves the usage database intact unless `--purge` is passed.

## Runtime root precedence

The runtime root is resolved in this order:

1. `--home <PATH>`
2. `LLMUSAGE_HOME`
3. `~/.llmusage`

Examples:

```powershell
llmusage --home .\.tmp-llmusage init
$env:LLMUSAGE_HOME = "D:\tmp\llmusage-home"
llmusage status
```

## Verify setup

```powershell
llmusage status
llmusage doctor
```

`status` summarizes the local database and sources. `doctor` runs read-only health checks unless you explicitly pass `--refresh-pricing <file>`.
