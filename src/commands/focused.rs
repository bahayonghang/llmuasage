use super::cli_errors::Diagnostic;
use crate::common::i18n::commands::{
    DiagnosticFacts as Facts, reports::DiagnosticFacts as ReportFacts,
};
use anyhow::{Result, bail};
use clap::{Args, Subcommand};
use tracing::debug;

use rusqlite::Connection;

use crate::{
    app::AppContext,
    models::SourceKind,
    query::{
        Dashboard,
        reports::{self, PeriodKind},
    },
    store::Store,
    tui::report_table,
};

use super::{
    report_args::{
        DailyArgs, MonthlyArgs, ReportCommonArgs, SessionArgs, UnifiedReportArgs, WeeklyArgs,
    },
    unified_report,
};

/// One source host in the top-level command tree, for example `llmusage codex`.
#[derive(Debug, Args)]
pub struct SourceReportArgs {
    #[command(subcommand)]
    pub command: SourceReportCommand,
}

#[derive(Debug, Subcommand)]
pub enum SourceReportCommand {
    /// Show daily usage for this source.
    Daily(DailyArgs),
    /// Show weekly usage for this source.
    Weekly(WeeklyArgs),
    /// Show monthly usage for this source.
    Monthly(MonthlyArgs),
    /// Show session usage for this source.
    Session(SessionArgs),
}

pub async fn run(app: &AppContext, source: SourceKind, command: SourceReportCommand) -> Result<()> {
    match command {
        SourceReportCommand::Daily(mut args) => {
            inject_source(&mut args.common, source)?;
            run_daily(app, source, args).await
        }
        SourceReportCommand::Weekly(mut args) => {
            inject_source(&mut args.common, source)?;
            run_period(app, source, args.common, args.unified, PeriodKind::Weekly).await
        }
        SourceReportCommand::Monthly(mut args) => {
            inject_source(&mut args.common, source)?;
            run_period(app, source, args.common, args.unified, PeriodKind::Monthly).await
        }
        SourceReportCommand::Session(mut args) => {
            inject_source(&mut args.common, source)?;
            run_session(app, source, args).await
        }
    }
}

fn inject_source(common: &mut ReportCommonArgs, source: SourceKind) -> Result<()> {
    match common.source {
        Some(explicit) if explicit != source => bail!(Diagnostic::with_facts(
            format!(
                "`{}` source command conflicts with `--source {}`",
                source.as_str(),
                explicit.as_str()
            ),
            Facts::Reports(ReportFacts::SourceConflict { source, explicit }),
        )),
        _ => {
            common.source = Some(source);
            Ok(())
        }
    }
}

async fn run_daily(app: &AppContext, source: SourceKind, args: DailyArgs) -> Result<()> {
    if args.instances {
        bail!(Diagnostic::with_facts(
            "--instances is not supported for focused source reports",
            Facts::Reports(ReportFacts::FocusedInstances {})
        ));
    }

    debug!(
        event_code = "commands.focused.01",
        source = source.as_str(),
        "starting focused daily report output"
    );
    let store = Store::new(&app.paths)?;
    store.require_initialized()?;
    let dashboard = Dashboard::open(&store)?;
    let conn = dashboard.connection();
    let mut filter = args.common.to_filter(&store, args.project.clone())?;
    if args.all && (filter.since.is_some() || filter.until.is_some()) {
        bail!(Diagnostic::with_facts(
            "--all cannot be combined with --since or --until",
            Facts::Reports(ReportFacts::AllDates {})
        ));
    }

    if !args.unified.sections.is_empty() {
        let reports = focused_sections(
            conn,
            &filter,
            source,
            PeriodKind::Daily,
            &args.unified,
            args.all,
        )?;
        print_focused_sections(
            conn,
            &filter,
            &reports,
            source,
            PeriodKind::Daily,
            args.common.json,
            args.common.compact,
            args.common.no_cost,
        )?;
        return Ok(());
    }

    if !args.all {
        unified_report::apply_daily_default(&mut filter);
    }
    let report = reports::load_unified_report(conn, &filter, PeriodKind::Daily)?;
    print_focused_report(
        conn,
        &filter,
        &unified_report::focused_report(&report, source),
        source,
        args.common.json,
        args.common.compact,
        args.common.no_cost,
    )
}

async fn run_period(
    app: &AppContext,
    source: SourceKind,
    common: ReportCommonArgs,
    unified: UnifiedReportArgs,
    kind: PeriodKind,
) -> Result<()> {
    debug!(
        event_code = "commands.focused.02",
        source = source.as_str(),
        period = kind.rows_key(),
        "starting focused report output"
    );
    let store = Store::new(&app.paths)?;
    store.require_initialized()?;
    let dashboard = Dashboard::open(&store)?;
    let conn = dashboard.connection();
    let filter = common.to_filter(&store, None)?;

    if !unified.sections.is_empty() {
        let reports = focused_sections(conn, &filter, source, kind, &unified, false)?;
        return print_focused_sections(
            conn,
            &filter,
            &reports,
            source,
            kind,
            common.json,
            common.compact,
            common.no_cost,
        );
    }

    let report = reports::load_unified_report(conn, &filter, kind)?;
    print_focused_report(
        conn,
        &filter,
        &unified_report::focused_report(&report, source),
        source,
        common.json,
        common.compact,
        common.no_cost,
    )
}

async fn run_session(app: &AppContext, source: SourceKind, args: SessionArgs) -> Result<()> {
    if args.id.is_some() && !args.unified.sections.is_empty() {
        bail!(Diagnostic::with_facts(
            "--sections cannot be combined with --id",
            Facts::Reports(ReportFacts::SectionsId {})
        ));
    }

    debug!(
        event_code = "commands.focused.03",
        source = source.as_str(),
        "starting focused session report output"
    );
    let store = Store::new(&app.paths)?;
    store.require_initialized()?;
    let dashboard = Dashboard::open(&store)?;
    let conn = dashboard.connection();
    let filter = args.common.to_filter(&store, args.project.clone())?;

    if !args.unified.sections.is_empty() {
        let reports = focused_sections(
            conn,
            &filter,
            source,
            PeriodKind::Session,
            &args.unified,
            false,
        )?;
        return print_focused_sections(
            conn,
            &filter,
            &reports,
            source,
            PeriodKind::Session,
            args.common.json,
            args.common.compact,
            args.common.no_cost,
        );
    }

    let report = reports::load_unified_session_report(conn, &filter, args.id.as_deref())?;
    print_focused_report(
        conn,
        &filter,
        &unified_report::focused_report(&report, source),
        source,
        args.common.json,
        args.common.compact,
        args.common.no_cost,
    )
}

fn focused_sections(
    conn: &Connection,
    filter: &reports::ReportFilter,
    source: SourceKind,
    command_kind: PeriodKind,
    unified: &UnifiedReportArgs,
    daily_all: bool,
) -> Result<Vec<reports::UnifiedReport>> {
    unified_report::load_sections(conn, filter, command_kind, &unified.sections, daily_all).map(
        |reports| {
            reports
                .iter()
                .map(|report| unified_report::focused_report(report, source))
                .collect()
        },
    )
}

fn print_focused_report(
    conn: &Connection,
    filter: &reports::ReportFilter,
    report: &reports::UnifiedReport,
    source: SourceKind,
    json: bool,
    compact: bool,
    no_cost: bool,
) -> Result<()> {
    if json {
        let mut value = unified_report::focused_report_json(report, no_cost)?;
        unified_report::attach_hosts_json(conn, filter, report.kind, &mut value, no_cost)?;
        println!("{}", serde_json::to_string_pretty(&value)?);
    } else {
        println!(
            "{}",
            report_table::render_focused_table(
                report,
                source,
                compact,
                no_cost,
                report_table::ColorMode::from_env()
            )
        );
        unified_report::print_host_section(conn, filter, report.kind, compact, no_cost)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn print_focused_sections(
    conn: &Connection,
    filter: &reports::ReportFilter,
    reports: &[reports::UnifiedReport],
    source: SourceKind,
    command_kind: PeriodKind,
    json: bool,
    compact: bool,
    no_cost: bool,
) -> Result<()> {
    if json {
        let mut payload = unified_report::focused_sections_json(reports, command_kind, no_cost)?;
        unified_report::attach_hosts_ordered(conn, filter, command_kind, &mut payload, no_cost)?;
        println!("{}", serde_json::to_string_pretty(&payload)?);
    } else {
        let color_mode = report_table::ColorMode::from_env();
        for (index, report) in reports.iter().enumerate() {
            if index > 0 {
                println!();
            }
            println!(
                "{}",
                report_table::render_focused_table(report, source, compact, no_cost, color_mode)
            );
        }
        unified_report::print_host_section(conn, filter, command_kind, compact, no_cost)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use clap::Parser;

    use super::*;
    use crate::commands::Cli;

    #[test]
    fn all_source_period_commands_parse() {
        for command in [
            "claude",
            "codex",
            "opencode",
            "antigravity",
            "antigravity-ide",
            "antigravity-app",
        ] {
            for period in ["daily", "weekly", "monthly", "session"] {
                assert!(
                    Cli::try_parse_from(["llmusage", command, period]).is_ok(),
                    "{command} {period} should parse"
                );
            }
        }
        assert!(
            Cli::try_parse_from(["llmusage", "codex", "blocks"]).is_err(),
            "blocks should stay outside the focused source command tree"
        );
    }

    #[test]
    fn source_injection_accepts_the_same_value_and_rejects_a_conflict() {
        let mut common = ReportCommonArgs::default();
        inject_source(&mut common, SourceKind::Codex).expect("source injection should work");
        inject_source(&mut common, SourceKind::Codex).expect("same source should be accepted");
        let err = inject_source(&mut common, SourceKind::Claude).expect_err("should conflict");
        assert!(err.to_string().contains("--source codex"));
    }

    #[test]
    fn localized_conflict_preserves_canonical_error_display() {
        use crate::common::i18n::{Language, with_language};
        for language in [Language::English, Language::Chinese] {
            with_language(language, || {
                let mut common = ReportCommonArgs {
                    source: Some(SourceKind::Codex),
                    ..Default::default()
                };
                let err = inject_source(&mut common, SourceKind::Claude).unwrap_err();
                assert_eq!(
                    err.to_string(),
                    "`claude` source command conflicts with `--source codex`"
                );
                let human = crate::commands::cli_errors::application_error(&err, language);
                assert!(
                    human.contains(language.select("conflicts", "冲突")),
                    "{human}"
                );
                assert!(human.contains("--source codex"));
            });
        }
    }

    #[test]
    fn ide_focused_command_uses_underscore_source_id() {
        let mut common = ReportCommonArgs::default();
        inject_source(&mut common, SourceKind::AntigravityIde).expect("IDE source injection");
        assert_eq!(common.source, Some(SourceKind::AntigravityIde));
        inject_source(&mut common, SourceKind::AntigravityIde).expect("same IDE source accepted");
        let err = inject_source(&mut common, SourceKind::Antigravity).expect_err("CLI conflicts");
        assert!(err.to_string().contains("--source antigravity_ide"));
        assert!(
            Cli::try_parse_from([
                "llmusage",
                "antigravity-ide",
                "daily",
                "--source",
                "antigravity_ide"
            ])
            .is_ok()
        );
    }
}
