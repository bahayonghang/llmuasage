# Getting started

Use this guide when you want a local database, a first report, and a browser dashboard without learning every command first.

## Requirements

For the CLI and browser dashboard, use `just` and Rust 1.97.0 via rustup. See [Windows desktop](./install-and-init#windows-desktop) for the separate native toolchain and installer.

## 1. Install from this checkout

```powershell
just install
```

This installs the CLI with `cargo +1.97.0 install --path . --locked --force`.

## 2. Initialize the local runtime

```powershell
llmusage init
```

`init` creates the runtime root and bootstraps SQLite. It does not install hooks/plugins or modify Codex, Claude Code, OpenCode, or Antigravity configuration.

Default paths:

| Item | Path |
| --- | --- |
| Runtime root | `~/.llmusage/` |
| Database | `~/.llmusage/llmusage.db` |
| Static exports | `~/.llmusage/exports/` |

Override the runtime root with `--home <PATH>` or `LLMUSAGE_HOME`.

## 3. Import local usage

```powershell
llmusage sync
```

`sync` parses local sources incrementally and writes normalized usage rows, 30-minute buckets, source-file diagnostics, and behavior facts.

Antigravity CLI, IDE and App passively read native `conversations/*.db` through separate `antigravity`, `antigravity_ide` and `antigravity_app` sources and one shared decoder. Hook-era rows are retained with a historical-accounting warning. Ordinary sync does not mix old accounting; successful explicit rebuild replaces parser history. `.pb` files are unsupported.

If this machine previously used a hook-enabled llmusage release, run `llmusage uninstall` once to remove legacy llmusage-owned hooks, plugins, and wrappers without deleting usage data.

Use a source filter when you only want one source:

```powershell
llmusage sync --source codex
```

To import usage from another machine you already control:

```powershell
llmusage remote add devbox user@devbox
llmusage sync
```

The remote host must have a compatible `llmusage` binary. Parsing stays on that host. `llmusage sync` pulls normalized shards over SSH. One unreachable host is skipped and does not fail the local sync.

## 4. Read the default report

```powershell
llmusage
```

With no subcommand, `llmusage` is the `daily` report. It shows the last 7 calendar days in the selected timezone, including today. `--timezone local` resolves the system IANA timezone and applies historical DST rules. If resolution fails, it uses the current fixed local offset. Pass UTC or a fixed offset such as `--timezone +08:00` for historical grouping with the same offset across dates and machines.

Use JSON for automation:

```powershell
llmusage daily --json --source antigravity
```

## 5. Open local dashboards

Terminal dashboard:

```powershell
llmusage dash
```

Browser dashboard:

```powershell
llmusage serve
```

`serve` binds to `127.0.0.1` by default, prints the local URL, and tries to open the default browser. For a remote server, use `serve --public --no-open --port 37421` only behind a firewall, SSH tunnel, or reverse proxy: the dashboard has no authentication or TLS.

On Windows, open the [GPUI desktop app](../dashboard/#desktop-app) to read the same profile without running `serve`.

Codex-only browser dashboard:

```powershell
llmusage codex-tracer
```

Use this when you want Codex-specific call and thread details in a dedicated `codex-tracer.db`.

## 6. Export an offline report

```powershell
llmusage export html --out .\llmusage-report
```

The export writes a static dashboard snapshot with `index.html`, `snapshot.json`, and `assets/*`.

## Next steps

- [First sync](./first-sync) for safe rebuild behavior and NDJSON progress.
- [First report](./first-report) for report filters and table semantics.
- [Codex Tracer](./codex-tracer) for the dedicated Codex dashboard and rebuild behavior.
- [Dashboard](../dashboard/) for `llmusage serve` filters, behavior panels, and degraded states.
- [Safety](../safety/) for local data paths and destructive boundaries.
- [CLI reference](../reference/cli) for exact flags.
