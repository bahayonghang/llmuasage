use std::{future::Future, path::PathBuf};

use anyhow::Result;
use clap::{Parser, Subcommand};
use tracing::{error, info};

use crate::{app::AppContext, models::SourceKind, store::Store};

pub mod blocks;
pub mod catalog;
pub mod clean;
pub mod cli_errors;
pub mod codex_tracer;
pub mod daily;
pub mod dash;
pub mod diagnostics;
pub mod doctor;
pub mod entrypoint;
pub mod export;
pub mod focused;
pub mod help;
pub mod init;
pub mod lang;
pub mod logs;
pub mod monthly;
pub mod remote;
pub mod report_args;
pub mod serve;
pub mod session;
pub mod setting;
pub mod source_status;
pub mod status;
pub mod statusline;
pub mod sync;
pub mod sync_progress;
pub(crate) mod sync_recovery;
pub mod sync_summary;
pub(crate) mod unified_report;
pub mod uninstall;
pub mod update;
pub mod weekly;

#[derive(Debug, Parser)]
#[command(
    name = "llmusage",
    version,
    about = "Local-first usage analytics for AI coding CLIs; defaults to the daily report"
)]
pub struct Cli {
    /// Override the llmusage runtime root directory (defaults to LLMUSAGE_HOME or ~/.llmusage).
    #[arg(long, global = true, value_name = "PATH")]
    pub home: Option<PathBuf>,

    #[command(flatten)]
    pub default_daily: report_args::DailyArgs,
    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Choose English or simplified Chinese for CLI and TUI text.
    Lang {
        language: Option<String>,
    },
    /// Open settings for the current CLI and TUI profile.
    Setting {
        #[command(subcommand)]
        command: Option<setting::SettingCommand>,
    },
    /// Show daily token/cost usage. This is also the default command.
    Daily(report_args::DailyArgs),
    /// Show monthly token/cost usage.
    Monthly(report_args::MonthlyArgs),
    /// Show weekly token/cost usage grouped by Monday week start.
    Weekly(report_args::WeeklyArgs),
    /// Show per-session token/cost usage.
    Session(report_args::SessionArgs),
    /// Show 5-hour usage blocks and burn-rate projections.
    Blocks(report_args::BlocksArgs),
    /// Show Claude-only daily, weekly, monthly, or session usage.
    Claude(focused::SourceReportArgs),
    /// Show Codex-only daily, weekly, monthly, or session usage.
    Codex(focused::SourceReportArgs),
    /// Show OpenCode-only daily, weekly, monthly, or session usage.
    Opencode(focused::SourceReportArgs),
    /// Show Antigravity CLI daily, weekly, monthly, or session usage.
    Antigravity(focused::SourceReportArgs),
    /// Show Antigravity IDE daily, weekly, monthly, or session usage.
    AntigravityIde(focused::SourceReportArgs),
    /// Show Antigravity App daily, weekly, monthly, or session usage.
    AntigravityApp(focused::SourceReportArgs),
    /// Print a single statusline-friendly usage summary.
    Statusline(report_args::StatuslineArgs),
    /// Bootstrap the local runtime and database.
    Init,
    Sync {
        /// Rebuild usage rows and buckets from local source files/DBs.
        #[arg(long)]
        rebuild: bool,
        /// Allow `--rebuild` to discard history whose inputs are missing or outside
        /// discovery. Grok still requires readable, complete, stable replay inputs.
        #[arg(long, requires = "rebuild")]
        allow_lossy_rebuild: bool,
        /// Restrict sync to one local source.
        #[arg(long, value_name = "SOURCE")]
        source: Option<String>,
        /// Import only events inside the latest N-day UTC window (1..=3650).
        /// Overrides shared days once. Rebuild ignores shared days. Bounded imports do not advance full-history cursors.
        #[arg(long)]
        recent_days: Option<u32>,
        /// Maximum parser worker concurrency (1..=32). Overrides shared concurrency once (default automatic).
        #[arg(long)]
        parallelism: Option<usize>,
        /// CCR provider activation JSONL used to attribute relay provider labels.
        #[arg(long, value_name = "PATH")]
        provider_map: Option<PathBuf>,
        /// Emit sync lifecycle events as NDJSON on stdout.
        #[arg(long)]
        json_events: bool,
        /// Show the per-source pipeline table (files, events, bytes, timings)
        /// instead of the token and cost summary.
        #[arg(long, conflicts_with = "json_events")]
        verbose: bool,
        /// Emit normalized shards as NDJSON on stdout without opening the user database.
        #[arg(
            long,
            conflicts_with_all = [
                "rebuild",
                "json_events",
                "verbose",
                "recent_days",
                "allow_lossy_rebuild",
                "provider_map"
            ]
        )]
        emit_shards: bool,
        /// RFC 3339 lower bound for `--emit-shards`.
        #[arg(long, value_name = "RFC3339", requires = "emit_shards")]
        since: Option<String>,
    },
    /// Register, list, remove, or import SSH remote hosts.
    Remote {
        #[command(subcommand)]
        command: remote::RemoteCommand,
    },
    Status,
    /// Show parser-backed source and monitor-only platform status.
    #[command(name = "source-status")]
    SourceStatus,
    Diagnostics {
        /// Write the diagnostics JSON dump to a file instead of stdout.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Mark a file as `deleted_by_user` and remove its cursor row, then
        /// exit. Pass an absolute file path. Combine with `--source` when
        /// the same path could exist in multiple sources.
        #[arg(long, value_name = "PATH")]
        forget_file: Option<PathBuf>,
        /// Restrict `--forget-file` to one source. Required when the same
        /// `file_path` may appear in multiple sources.
        #[arg(long, value_enum, requires = "forget_file")]
        source: Option<SourceKind>,
    },
    Doctor {
        #[arg(long)]
        json: bool,
        /// Local path to a litellm pricing snapshot. Copies the file into
        /// `~/.llmusage/pricing/` and recomputes per-event cost columns.
        /// llmusage refuses URLs in 0.5.x; remote fetch is a future patch.
        #[arg(long, value_name = "PATH")]
        refresh_pricing: Option<PathBuf>,
    },
    /// Manage the local pricing catalog overlay.
    Catalog {
        #[command(subcommand)]
        command: CatalogCommand,
    },
    /// Show a disk overview of the runtime root. `--yes` deletes expired copies.
    Clean {
        /// Delete expired migration copies and research baselines.
        #[arg(long)]
        yes: bool,
    },
    /// Query local structured runtime logs and recent run records.
    Logs {
        /// Number of recent log entries and run_log records to return.
        #[arg(long, default_value_t = 50)]
        limit: usize,
        /// Minimum tracing level to include.
        #[arg(long, value_parser = ["error", "warn", "info", "debug", "trace"])]
        level: Option<String>,
        /// Restrict to one tracked command label, such as `sync`.
        #[arg(long)]
        command: Option<String>,
        /// Emit machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    Serve {
        #[arg(long)]
        port: Option<u16>,
        /// Listen on all network interfaces. This exposes the dashboard and JSON API.
        #[arg(long)]
        public: bool,
        /// Start the dashboard without opening a browser.
        #[arg(long)]
        no_open: bool,
    },
    /// Interactive terminal dashboard (replaces `tui`).
    Dash,
    /// Deprecated alias for `dash`; dispatch calls `dash::run` with a warning.
    #[command(hide = true)]
    Tui,
    Export {
        #[command(subcommand)]
        command: ExportCommand,
    },
    Uninstall {
        #[arg(long)]
        purge: bool,
    },
    /// Update llmusage from the official GitHub repository.
    Update {
        /// Preview the Cargo install command without updating.
        #[arg(short, long)]
        check: bool,
        /// Update channel: main is stable; dev contains unreleased changes.
        #[arg(value_enum, default_value_t = update::UpdateChannel::Main)]
        channel: update::UpdateChannel,
    },
    /// Codex-specific usage tracker with detailed token accounting and thread tracking.
    #[command(name = "codex-tracer")]
    CodexTracer {
        /// Port to listen on (default: 8765)
        #[arg(long, default_value_t = 8765)]
        port: u16,
        /// Don't automatically open browser
        #[arg(long)]
        no_open: bool,
        /// Rebuild database from JSONL files
        #[arg(long)]
        rebuild: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum ExportCommand {
    Html {
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
pub enum CatalogCommand {
    /// Validate and activate a local v2 overlay file.
    Apply {
        #[arg(value_name = "PATH")]
        path: PathBuf,
    },
    /// Show the base, overlay, and effective catalog layers.
    Status {
        /// Emit machine-readable JSON.
        #[arg(long)]
        json: bool,
    },
    /// Remove the overlay and restore its recorded base catalog.
    Reset,
}

async fn run_tracked<T, Fut, S>(
    store: &crate::store::Store,
    command: &str,
    body: Fut,
    success_summary: S,
) -> Result<T>
where
    Fut: Future<Output = Result<T>>,
    S: FnOnce(&T) -> Option<String>,
{
    let run_id = store.run_log().record_run_start(command)?;
    info!(
        event_code = "commands.mod.01",
        command, run_id, "run started"
    );
    match body.await {
        Ok(value) => {
            let summary = success_summary(&value);
            store
                .run_log()
                .finish_run(run_id, "success", summary.as_deref(), None)?;
            info!(
                event_code = "commands.mod.02",
                command,
                run_id,
                status = "success",
                summary = summary.as_deref().unwrap_or(""),
                "run finished"
            );
            Ok(value)
        }
        Err(err) => {
            if let Err(finish_err) = store.run_log().finish_run(
                run_id,
                "failed",
                None,
                Some(&cli_errors::canonical_detail(&err)),
            ) {
                return Err(err.context(format!(
                    "记录 {command} 失败 run_log 时也失败: {finish_err}"
                )));
            }
            let failure = crate::sync::failure::log_facts(&err);
            let diagnostic = cli_errors::log_facts(&err);
            error!(event_code = "commands.mod.03", command,
                failure_code = failure.as_ref().map(|(code, _)| *code),
                failure_facts = failure.as_ref().map(|(_, facts)| facts.as_str()),
                diagnostic_code = diagnostic.as_ref().map(|(code, _)| *code),
                diagnostic_facts = diagnostic.as_ref().map(|(_, facts)| facts.as_str()),
                run_id,
                status = "failed",
                error = %err,
                "run failed"
            );
            Err(err)
        }
    }
}

/// Records `run_log` plus `error!` for report and catalog commands that do not
/// already wrap themselves in `run_tracked`. Uninitialized homes cannot
/// write `run_log`; those failures still emit `error!`.
async fn run_logged<Fut>(app: &AppContext, command: &str, body: Fut) -> Result<()>
where
    Fut: Future<Output = Result<()>>,
{
    let store = Store::new(&app.paths)?;
    match store.require_initialized() {
        Ok(()) => run_tracked(&store, command, body, |_| None).await,
        Err(_) => run_untracked(command, body).await,
    }
}

/// Emits `error!` when `body` fails. Does not open Store or write `run_log`,
/// so read-only commands can run while another holder owns the worker lock.
async fn run_untracked<Fut>(command: &str, body: Fut) -> Result<()>
where
    Fut: Future<Output = Result<()>>,
{
    match body.await {
        Ok(value) => Ok(value),
        Err(err) => {
            let failure = crate::sync::failure::log_facts(&err);
            let diagnostic = cli_errors::log_facts(&err);
            error!(event_code = "commands.mod.04", command,
                failure_code = failure.as_ref().map(|(code, _)| *code),
                failure_facts = failure.as_ref().map(|(_, facts)| facts.as_str()),
                diagnostic_code = diagnostic.as_ref().map(|(code, _)| *code),
                diagnostic_facts = diagnostic.as_ref().map(|(_, facts)| facts.as_str()),
                error = %err, "run failed");
            Err(err)
        }
    }
}

pub async fn dispatch(app: AppContext, cli: Cli) -> Result<()> {
    match cli.command {
        Some(Commands::Lang { language }) => lang::run(&app.paths.root_dir, language.as_deref()),
        Some(Commands::Setting { command }) => setting::run(&app.paths.root_dir, command.as_ref()),
        None => run_logged(&app, "daily", daily::run(&app, cli.default_daily)).await,
        Some(Commands::Daily(args)) => run_logged(&app, "daily", daily::run(&app, args)).await,
        Some(Commands::Monthly(args)) => {
            run_logged(&app, "monthly", monthly::run(&app, args)).await
        }
        Some(Commands::Weekly(args)) => run_logged(&app, "weekly", weekly::run(&app, args)).await,
        Some(Commands::Session(args)) => {
            run_logged(&app, "session", session::run(&app, args)).await
        }
        Some(Commands::Blocks(args)) => run_logged(&app, "blocks", blocks::run(&app, args)).await,
        Some(Commands::Claude(args)) => {
            run_logged(
                &app,
                "claude",
                focused::run(&app, SourceKind::Claude, args.command),
            )
            .await
        }
        Some(Commands::Codex(args)) => {
            run_logged(
                &app,
                "codex",
                focused::run(&app, SourceKind::Codex, args.command),
            )
            .await
        }
        Some(Commands::Opencode(args)) => {
            run_logged(
                &app,
                "opencode",
                focused::run(&app, SourceKind::Opencode, args.command),
            )
            .await
        }
        Some(Commands::Antigravity(args)) => {
            run_logged(
                &app,
                "antigravity",
                focused::run(&app, SourceKind::Antigravity, args.command),
            )
            .await
        }
        Some(Commands::AntigravityIde(args)) => {
            run_logged(
                &app,
                "antigravity-ide",
                focused::run(&app, SourceKind::AntigravityIde, args.command),
            )
            .await
        }
        Some(Commands::AntigravityApp(args)) => {
            run_logged(
                &app,
                "antigravity-app",
                focused::run(&app, SourceKind::AntigravityApp, args.command),
            )
            .await
        }
        Some(Commands::Statusline(args)) => statusline::run(&app, args).await,
        Some(Commands::Init) => init::run(&app).await,
        Some(Commands::Sync {
            rebuild,
            allow_lossy_rebuild,
            source,
            recent_days,
            parallelism,
            provider_map,
            json_events,
            verbose,
            emit_shards,
            since,
        }) => {
            if emit_shards {
                return sync::emit_shards(
                    &app,
                    sync::EmitShardOptions {
                        source,
                        parallelism,
                        since,
                    },
                )
                .await;
            }
            let request = cli_errors::validate_sync_request(crate::sync::SyncRequestInput {
                rebuild,
                source,
                recent_days,
                parallelism,
            })?;
            sync::run_with_summary_detail(
                &app,
                sync::SyncRunOptions {
                    rebuild: request.rebuild(),
                    source: request.source_kind(),
                    recent_days: request.recent_days(),
                    parallelism,
                    provider_map,
                    json_events,
                    allow_lossy_rebuild,
                    interactive_terminal: false,
                    recovery_prompt: None,
                    pricing_fetcher: None,
                },
                if verbose {
                    sync_summary::SummaryDetail::Pipeline
                } else {
                    sync_summary::SummaryDetail::Usage
                },
            )
            .await
        }
        Some(Commands::Remote { command }) => remote::run(&app, command).await,
        Some(Commands::Status) => run_untracked("status", status::run(&app)).await,
        Some(Commands::SourceStatus) => {
            run_untracked("source-status", source_status::run(&app)).await
        }
        Some(Commands::Diagnostics {
            out,
            forget_file,
            source,
        }) => {
            run_untracked(
                "diagnostics",
                diagnostics::run(&app, out, forget_file, source),
            )
            .await
        }
        Some(Commands::Doctor {
            json,
            refresh_pricing,
        }) => run_untracked("doctor", doctor::run(&app, json, refresh_pricing)).await,
        Some(Commands::Clean { yes }) => run_untracked("clean", clean::run(&app, yes)).await,
        Some(Commands::Catalog { command }) => match command {
            CatalogCommand::Apply { path } => {
                run_logged(&app, "catalog apply", catalog::apply(&app, &path)).await
            }
            CatalogCommand::Status { json } => {
                run_logged(&app, "catalog status", catalog::status(&app, json)).await
            }
            CatalogCommand::Reset => run_logged(&app, "catalog reset", catalog::reset(&app)).await,
        },
        Some(Commands::Logs {
            limit,
            level,
            command,
            json,
        }) => run_untracked("logs", logs::run(&app, limit, level, command, json)).await,
        Some(Commands::Serve {
            port,
            public,
            no_open,
        }) => serve::run_with_options(&app, port, public, no_open).await,
        Some(Commands::Dash) => run_untracked("dash", dash::run(&app, false)).await,
        Some(Commands::Tui) => run_untracked("tui", dash::run(&app, true)).await,
        Some(Commands::Export { command }) => match command {
            ExportCommand::Html { out } => export::run_html(&app, out).await,
        },
        Some(Commands::Uninstall { purge }) => uninstall::run(&app, purge).await,
        Some(Commands::Update { check, channel }) => {
            // Self-update must not open SQLite or wait on the worker lock.
            match update::run(channel, check) {
                Ok(()) => Ok(()),
                Err(err) => {
                    let diagnostic = cli_errors::log_facts(&err);
                    error!(event_code = "commands.mod.05", command = "update",
                        diagnostic_code = diagnostic.as_ref().map(|(code, _)| *code),
                        diagnostic_facts = diagnostic.as_ref().map(|(_, facts)| facts.as_str()),
                        error = %err, "run failed");
                    Err(err)
                }
            }
        }
        Some(Commands::CodexTracer {
            port,
            no_open,
            rebuild,
        }) => codex_tracer::run(&app, port, !no_open, rebuild).await,
    }
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, Parser};

    use super::{Cli, Commands};

    #[test]
    fn source_filter_parses_transport_text_and_shared_validator_rejects_unknown() {
        let cli = Cli::try_parse_from(["llmusage", "sync", "--source", "antigravity"])
            .expect("antigravity should be accepted");
        match cli.command {
            Some(Commands::Sync { source, .. }) => {
                assert_eq!(source.as_deref(), Some("antigravity"));
            }
            other => panic!("unexpected command: {other:?}"),
        }

        let cli = Cli::try_parse_from(["llmusage", "sync", "--source", "gemini"])
            .expect("transport layer accepts text before shared validation");
        let Some(Commands::Sync { source, .. }) = cli.command else {
            panic!("unexpected command")
        };
        let error = crate::sync::ValidatedSyncRequest::new(crate::sync::SyncRequestInput {
            source,
            ..Default::default()
        })
        .expect_err("unknown source must fail shared validation");
        assert_eq!(error.code.as_str(), "unknown_source");
    }

    #[test]
    fn source_status_parses_from_args() {
        let cli =
            Cli::try_parse_from(["llmusage", "source-status"]).expect("source-status should parse");
        assert!(matches!(cli.command, Some(Commands::SourceStatus)));
    }

    #[test]
    fn source_status_visible_in_help_text() {
        let help = Cli::command().render_help().to_string();
        assert!(
            help.contains("source-status"),
            "expected `source-status` in help output, got: {help}"
        );
    }

    #[test]
    fn serve_parses_public_and_no_open_flags() {
        let local = Cli::try_parse_from(["llmusage", "serve"])
            .expect("serve should retain its local defaults");
        assert!(matches!(
            local.command,
            Some(Commands::Serve {
                port: None,
                public: false,
                no_open: false,
            })
        ));

        let public = Cli::try_parse_from([
            "llmusage",
            "serve",
            "--public",
            "--no-open",
            "--port",
            "37421",
        ])
        .expect("serve public flags should parse");
        assert!(matches!(
            public.command,
            Some(Commands::Serve {
                port: Some(37421),
                public: true,
                no_open: true,
            })
        ));
    }

    #[test]
    fn catalog_subcommands_parse() {
        let apply = Cli::try_parse_from(["llmusage", "catalog", "apply", "overlay.json"])
            .expect("catalog apply should parse");
        assert!(matches!(
            apply.command,
            Some(Commands::Catalog {
                command: super::CatalogCommand::Apply { .. }
            })
        ));

        let status = Cli::try_parse_from(["llmusage", "catalog", "status", "--json"])
            .expect("catalog status should parse");
        assert!(matches!(
            status.command,
            Some(Commands::Catalog {
                command: super::CatalogCommand::Status { json: true }
            })
        ));

        let reset = Cli::try_parse_from(["llmusage", "catalog", "reset"])
            .expect("catalog reset should parse");
        assert!(matches!(
            reset.command,
            Some(Commands::Catalog {
                command: super::CatalogCommand::Reset
            })
        ));
    }

    #[test]
    fn clean_parses_yes_and_global_home() {
        let plain = Cli::try_parse_from(["llmusage", "clean"]).expect("clean should parse");
        assert!(plain.home.is_none());
        assert!(matches!(
            plain.command,
            Some(Commands::Clean { yes: false })
        ));

        let deleting = Cli::try_parse_from([
            "llmusage",
            "--home",
            "D:/tmp/llmusage-home",
            "clean",
            "--yes",
        ])
        .expect("clean --yes should parse");
        assert_eq!(
            deleting.home.as_deref(),
            Some(std::path::Path::new("D:/tmp/llmusage-home"))
        );
        assert!(matches!(
            deleting.command,
            Some(Commands::Clean { yes: true })
        ));
    }

    #[test]
    fn update_parses_supported_channels_and_rejects_others() {
        let stable = Cli::try_parse_from(["llmusage", "update"])
            .expect("update should default to the stable channel");
        assert!(matches!(
            stable.command,
            Some(Commands::Update {
                check: false,
                channel: super::update::UpdateChannel::Main,
            })
        ));

        let dev = Cli::try_parse_from(["llmusage", "update", "--check", "dev"])
            .expect("dev should be a supported update channel");
        assert!(matches!(
            dev.command,
            Some(Commands::Update {
                check: true,
                channel: super::update::UpdateChannel::Dev,
            })
        ));

        let error = Cli::try_parse_from(["llmusage", "update", "feature-branch"])
            .expect_err("arbitrary branches must be rejected");
        assert!(error.to_string().contains("possible values: main, dev"));
    }

    #[test]
    fn remote_subcommands_parse() {
        let add = Cli::try_parse_from([
            "llmusage",
            "remote",
            "add",
            "devbox",
            "me@devbox",
            "--command",
            "docker exec c1 llmusage",
        ])
        .expect("remote add should parse");
        assert!(matches!(
            add.command,
            Some(Commands::Remote {
                command: super::remote::RemoteCommand::Add { .. }
            })
        ));

        let handshake = Cli::try_parse_from(["llmusage", "remote", "handshake"])
            .expect("hidden handshake should parse");
        assert!(matches!(
            handshake.command,
            Some(Commands::Remote {
                command: super::remote::RemoteCommand::Handshake
            })
        ));
    }

    #[test]
    fn sync_emit_shards_parses_and_conflicts_with_rebuild() {
        let emit = Cli::try_parse_from([
            "llmusage",
            "sync",
            "--emit-shards",
            "--since",
            "2026-08-20T00:00:00Z",
        ])
        .expect("emit-shards should parse");
        match emit.command {
            Some(Commands::Sync {
                emit_shards: true,
                since: Some(since),
                ..
            }) => assert_eq!(since, "2026-08-20T00:00:00Z"),
            other => panic!("unexpected command: {other:?}"),
        }
        Cli::try_parse_from(["llmusage", "sync", "--emit-shards", "--rebuild"])
            .expect_err("emit-shards conflicts with rebuild");
    }

    #[test]
    fn update_help_documents_channels_and_check_mode() {
        let mut command = Cli::command();
        let help = command
            .find_subcommand_mut("update")
            .expect("update subcommand should exist")
            .render_help()
            .to_string();
        assert!(help.contains("[default: main]"));
        assert!(help.contains("possible values: main, dev"));
        assert!(help.contains("--check"));
    }
}
