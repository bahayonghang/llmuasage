use std::collections::BTreeSet;
use std::fmt::Write as _;

use crate::common::i18n::commands::reports::{self as copy, Message as Msg};
use crossterm::style::{Color, Stylize, style};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::models::SourceKind;
use crate::query::reports::{
    BlockReportRow, DailyReportRow, ModelCostBreakdown, MonthlyReportRow, ProjectSummary,
    ReportNotes, SessionReportRow, TokenTotals, UnifiedAgent, UnifiedReport, UnifiedRow,
};

pub use crate::tui::format::{
    cost as format_cost, grouped as format_count, token_compact as format_token_compact,
};

const COMPACT_THRESHOLD: usize = 100;
const UNIFIED_COMPACT_THRESHOLD: usize = 140;
const MAX_MODELS_DISPLAYED: usize = 3;

#[derive(Clone, Copy)]
enum Align {
    Left,
    Right,
}

struct Column {
    header: Msg,
    align: Align,
}

pub fn render_daily_table(
    rows: &[DailyReportRow],
    totals: Option<&TokenTotals>,
    compact: bool,
    show_project: bool,
    no_cost: bool,
) -> String {
    let compact = compact_mode(compact);
    let mut table_rows = Vec::new();
    for row in rows {
        table_rows.push(period_row(
            &row.date,
            row.project.as_ref(),
            &row.models_used,
            &row.totals,
            compact,
            show_project,
            no_cost,
        ));
        append_breakdowns(
            &mut table_rows,
            &row.model_breakdowns,
            compact,
            show_project,
            no_cost,
        );
    }
    if let Some(totals) = totals {
        table_rows.push(period_total_row(totals, compact, show_project, no_cost));
    }
    let columns = period_columns(Msg::Date, compact, show_project, no_cost);
    render_table(&columns, &table_rows)
}

pub fn render_daily_summary_table(
    rows: &[DailyReportRow],
    totals: Option<&TokenTotals>,
    compact: bool,
    color_mode: ColorMode,
) -> String {
    let compact = compact_mode(compact);
    let mut table_rows = Vec::new();
    for row in rows {
        table_rows.push(daily_summary_row(row, compact));
        append_daily_summary_breakdowns(&mut table_rows, &row.model_breakdowns, compact);
    }
    if let Some(totals) = totals {
        table_rows.push(daily_summary_total_row(totals, compact));
    }
    render_table_styled(
        &daily_summary_columns(compact),
        &table_rows,
        Some(TableStyle {
            color_mode,
            accent: Some(source_color(SourceKind::Codex)),
            notes_dim: true,
            dim_placeholders: false,
        }),
    )
}

pub fn render_unified_table(
    report: &UnifiedReport,
    compact: bool,
    no_cost: bool,
    color_mode: ColorMode,
) -> String {
    let compact = compact || terminal_width() < UNIFIED_COMPACT_THRESHOLD;
    let mut table_rows = Vec::new();
    for row in &report.rows {
        table_rows.push(unified_row(row, compact, false, no_cost));
        if row.agent_breakdowns.is_empty() {
            append_unified_breakdowns(&mut table_rows, &row.model_breakdowns, compact, no_cost);
            continue;
        }
        for agent_row in &row.agent_breakdowns {
            table_rows.push(unified_row(agent_row, compact, true, no_cost));
            append_unified_breakdowns(
                &mut table_rows,
                &agent_row.model_breakdowns,
                compact,
                no_cost,
            );
        }
    }
    if !report.rows.is_empty() {
        table_rows.push(unified_total_row(&report.totals(), compact, no_cost));
    }

    let detected = report.detected_labels();
    let title = copy::unified_title(
        report.kind,
        &if detected.is_empty() {
            Msg::None.text().to_string()
        } else {
            detected.join(", ")
        },
    );
    let table = render_table_styled(
        &unified_columns(copy::period_column(report.kind), compact, no_cost),
        &table_rows,
        Some(TableStyle {
            color_mode,
            accent: None,
            notes_dim: false,
            dim_placeholders: true,
        }),
    );
    format!(
        "{title}\n{}",
        style_unified_source_labels(table, report, color_mode)
    )
}

pub fn render_focused_table(
    report: &UnifiedReport,
    source: SourceKind,
    compact: bool,
    no_cost: bool,
    color_mode: ColorMode,
) -> String {
    let compact = compact_mode(compact);
    let mut table_rows = Vec::new();
    for row in &report.rows {
        table_rows.push(focused_row(row, compact, no_cost));
        append_focused_breakdowns(&mut table_rows, &row.model_breakdowns, compact, no_cost);
    }
    if !report.rows.is_empty() {
        table_rows.push(focused_total_row(&report.totals(), compact, no_cost));
    }

    let title = render_source_title(
        source,
        &copy::focused_title(&UnifiedAgent::Source(source).display_name(), report.kind),
        color_mode,
    );
    format!(
        "{title}\n{}",
        render_table_styled(
            &focused_columns(copy::period_column(report.kind), compact, no_cost),
            &table_rows,
            Some(TableStyle {
                color_mode,
                accent: Some(source_color(source)),
                notes_dim: false,
                dim_placeholders: true,
            }),
        )
    )
}

pub fn render_daily_source_table(rows: &[DailyReportRow], totals: Option<&TokenTotals>) -> String {
    render_table(
        &daily_source_columns(),
        &daily_source_table_rows(rows, totals),
    )
}

pub fn render_daily_source_table_styled(
    source: SourceKind,
    rows: &[DailyReportRow],
    totals: Option<&TokenTotals>,
    color_mode: ColorMode,
) -> String {
    render_table_styled(
        &daily_source_columns(),
        &daily_source_table_rows(rows, totals),
        Some(TableStyle {
            color_mode,
            accent: Some(source_color(source)),
            notes_dim: true,
            dim_placeholders: false,
        }),
    )
}

pub fn render_source_title(source: SourceKind, title: &str, color_mode: ColorMode) -> String {
    if !color_mode.enabled() {
        return title.to_string();
    }
    style(title).with(source_color(source)).bold().to_string()
}

pub fn render_monthly_table(
    rows: &[MonthlyReportRow],
    totals: Option<&TokenTotals>,
    compact: bool,
) -> String {
    let compact = compact_mode(compact);
    let mut table_rows = Vec::new();
    for row in rows {
        table_rows.push(period_row(
            &row.month,
            None,
            &row.models_used,
            &row.totals,
            compact,
            false,
            false,
        ));
        append_breakdowns(
            &mut table_rows,
            &row.model_breakdowns,
            compact,
            false,
            false,
        );
    }
    if let Some(totals) = totals {
        table_rows.push(period_total_row(totals, compact, false, false));
    }
    let columns = period_columns(Msg::Month, compact, false, false);
    render_table(&columns, &table_rows)
}

pub fn render_session_table(
    rows: &[SessionReportRow],
    totals: Option<&TokenTotals>,
    compact: bool,
) -> String {
    let compact = compact_mode(compact);
    let columns = session_columns(compact);
    let mut table_rows = Vec::new();
    for row in rows {
        let project = row
            .project
            .as_ref()
            .map(project_name)
            .unwrap_or_else(|| "-".to_string());
        let session = shorten(&row.session_id, 28);
        if compact {
            table_rows.push(vec![
                session,
                project,
                format_models(&row.models_used),
                format_count(row.totals.input_tokens),
                format_count(row.totals.output_tokens),
                format_cost(row.totals.estimated_cost_usd),
                row.last_activity_at.clone(),
            ]);
        } else {
            table_rows.push(vec![
                session,
                project,
                format_models(&row.models_used),
                format_count(row.totals.input_tokens),
                format_count(row.totals.output_tokens),
                format_count(row.totals.reasoning_output_tokens),
                format_count(row.totals.cache_read_tokens),
                format_count(row.totals.total_tokens),
                format_cost(row.totals.estimated_cost_usd),
                row.last_activity_at.clone(),
                format_active_span(row.active_minutes, row.span_minutes),
            ]);
        }
        append_breakdowns(&mut table_rows, &row.model_breakdowns, compact, true, false);
    }
    if let Some(totals) = totals {
        table_rows.push(session_total_row(totals, compact));
    }
    render_table(&columns, &table_rows)
}

pub fn render_blocks_table(rows: &[BlockReportRow], compact: bool, no_cost: bool) -> String {
    let compact = compact_mode(compact);
    let mut columns = if compact {
        vec![
            column(Msg::Block, Align::Left),
            column(Msg::Models, Align::Left),
            column(Msg::TotalTokens, Align::Right),
            column(Msg::Burn, Align::Right),
            column(Msg::Projected, Align::Right),
            column(Msg::CostUsd, Align::Right),
            column(Msg::Active, Align::Left),
        ]
    } else {
        vec![
            column(Msg::Block, Align::Left),
            column(Msg::Models, Align::Left),
            column(Msg::Input, Align::Right),
            column(Msg::Output, Align::Right),
            column(Msg::Reasoning, Align::Right),
            column(Msg::CacheRead, Align::Right),
            column(Msg::TotalTokens, Align::Right),
            column(Msg::Burn, Align::Right),
            column(Msg::Projected, Align::Right),
            column(Msg::Limit, Align::Right),
            column(Msg::CostUsd, Align::Right),
            column(Msg::Active, Align::Left),
        ]
    };
    if no_cost {
        columns.remove(columns.len() - 2);
    }
    let table_rows = rows
        .iter()
        .map(|row| {
            let block = format!("{} -> {}", row.start_at, row.end_at);
            let active = if row.is_active {
                Msg::Yes.text()
            } else {
                Msg::No.text()
            }
            .to_string();
            let mut cells = if compact {
                vec![
                    block,
                    format_models(&row.models_used),
                    format_count(row.totals.total_tokens),
                    format_count(row.burn_rate_tokens_per_hour.round() as i64),
                    format_count(row.projected_total_tokens),
                    format_cost(row.totals.estimated_cost_usd),
                    active,
                ]
            } else {
                vec![
                    block,
                    format_models(&row.models_used),
                    format_count(row.totals.input_tokens),
                    format_count(row.totals.output_tokens),
                    format_count(row.totals.reasoning_output_tokens),
                    format_count(row.totals.cache_read_tokens),
                    format_count(row.totals.total_tokens),
                    format_count(row.burn_rate_tokens_per_hour.round() as i64),
                    format_count(row.projected_total_tokens),
                    row.token_limit
                        .map(|value| format_count(value as i64))
                        .unwrap_or_else(|| "-".to_string()),
                    format_cost(row.totals.estimated_cost_usd),
                    active,
                ]
            };
            if no_cost {
                cells.remove(cells.len() - 2);
            }
            cells
        })
        .collect::<Vec<_>>();
    render_table(&columns, &table_rows)
}

pub fn format_totals(totals: &TokenTotals) -> String {
    let tokens = format_count(totals.total_tokens);
    let cost = format_cost(totals.estimated_cost_usd);
    match crate::common::i18n::current() {
        crate::common::i18n::Language::English => {
            format!("Total: {tokens} tokens, {cost} estimated")
        }
        crate::common::i18n::Language::Chinese => format!("合计：{tokens} tokens，预估 {cost}"),
    }
}

/// Formats `active/span` durations for the session table, e.g. `1.2h/3.5h`.
fn format_active_span(active_minutes: i64, span_minutes: i64) -> String {
    format!(
        "{}/{}",
        format_minutes(active_minutes),
        format_minutes(span_minutes)
    )
}

fn format_minutes(minutes: i64) -> String {
    if minutes <= 0 {
        "0m".to_string()
    } else if minutes < 60 {
        format!("{minutes}m")
    } else {
        format!("{:.1}h", minutes as f64 / 60.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    Auto,
    Always,
    Never,
}

impl ColorMode {
    pub fn from_env() -> Self {
        if env_flag("LLMUSAGE_FORCE_COLOR") || env_flag("CLICOLOR_FORCE") {
            return Self::Always;
        }
        if std::env::var_os("NO_COLOR").is_some() || env_flag("LLMUSAGE_NO_COLOR") {
            return Self::Never;
        }
        Self::Auto
    }

    pub fn stderr_enabled(self) -> bool {
        match self {
            Self::Always => true,
            Self::Never => false,
            Self::Auto => stderr_is_terminal(),
        }
    }

    fn enabled(self) -> bool {
        match self {
            Self::Always => true,
            Self::Never => false,
            Self::Auto => stdout_is_terminal(),
        }
    }
}

fn period_columns(
    first_header: Msg,
    compact: bool,
    show_project: bool,
    no_cost: bool,
) -> Vec<Column> {
    let mut columns = vec![column(first_header, Align::Left)];
    if show_project {
        columns.push(column(Msg::Project, Align::Left));
    }
    columns.push(column(Msg::Models, Align::Left));
    columns.push(column(Msg::Input, Align::Right));
    columns.push(column(Msg::Output, Align::Right));
    if !compact {
        columns.push(column(Msg::Reasoning, Align::Right));
        columns.push(column(Msg::CacheRead, Align::Right));
        columns.push(column(Msg::TotalTokens, Align::Right));
    }
    if !no_cost {
        columns.push(column(Msg::CostUsd, Align::Right));
    }
    columns
}

fn daily_source_columns() -> Vec<Column> {
    vec![
        column(Msg::Date, Align::Left),
        column(Msg::Conv, Align::Right),
        column(Msg::Models, Align::Left),
        column(Msg::Input, Align::Right),
        column(Msg::Cache, Align::Right),
        column(Msg::Output, Align::Right),
        column(Msg::Reason, Align::Right),
        column(Msg::All, Align::Right),
        column(Msg::Cost, Align::Right),
        column(Msg::Notes, Align::Left),
    ]
}

fn daily_summary_columns(compact: bool) -> Vec<Column> {
    let mut columns = vec![
        column(Msg::Date, Align::Left),
        column(Msg::Models, Align::Left),
        column(Msg::Input, Align::Right),
        column(Msg::Output, Align::Right),
    ];
    if !compact {
        columns.push(column(Msg::CacheCreate, Align::Right));
        columns.push(column(Msg::CacheRead, Align::Right));
        columns.push(column(Msg::TotalTokens, Align::Right));
    }
    columns.push(column(Msg::CostUsd, Align::Right));
    columns
}

fn unified_columns(first_column: Msg, compact: bool, no_cost: bool) -> Vec<Column> {
    let mut columns = vec![
        column(first_column, Align::Left),
        column(Msg::Agent, Align::Left),
        column(Msg::Models, Align::Left),
        column(Msg::Input, Align::Right),
        column(Msg::Output, Align::Right),
    ];
    if !compact {
        columns.push(column(Msg::CacheCreate, Align::Right));
        columns.push(column(Msg::CacheRead, Align::Right));
        columns.push(column(Msg::TotalTokens, Align::Right));
    }
    if !no_cost {
        columns.push(column(Msg::CostUsd, Align::Right));
    }
    columns
}

fn focused_columns(first_column: Msg, compact: bool, no_cost: bool) -> Vec<Column> {
    let mut columns = vec![
        column(first_column, Align::Left),
        column(Msg::Models, Align::Left),
        column(Msg::Input, Align::Right),
        column(Msg::Output, Align::Right),
    ];
    if !compact {
        columns.push(column(Msg::CacheCreate, Align::Right));
        columns.push(column(Msg::CacheRead, Align::Right));
        columns.push(column(Msg::TotalTokens, Align::Right));
    }
    if !no_cost {
        columns.push(column(Msg::CostUsd, Align::Right));
    }
    columns
}

fn daily_source_table_rows(
    rows: &[DailyReportRow],
    totals: Option<&TokenTotals>,
) -> Vec<Vec<String>> {
    let mut table_rows = Vec::new();
    for row in rows {
        table_rows.push(daily_source_row(row));
        append_daily_source_breakdowns(&mut table_rows, &row.model_breakdowns);
    }
    if let Some(totals) = totals {
        let conversation_count = rows.iter().map(|row| row.conversation_count).sum::<usize>();
        let notes = rows.iter().fold(ReportNotes::default(), |mut notes, row| {
            notes.unpriced |= row.notes.unpriced;
            notes.reason_not_reported |= row.notes.reason_not_reported;
            notes
        });
        table_rows.push(daily_source_total_row(totals, conversation_count, &notes));
    }
    table_rows
}

fn session_columns(compact: bool) -> Vec<Column> {
    if compact {
        vec![
            column(Msg::Session, Align::Left),
            column(Msg::Project, Align::Left),
            column(Msg::Models, Align::Left),
            column(Msg::Input, Align::Right),
            column(Msg::Output, Align::Right),
            column(Msg::CostUsd, Align::Right),
            column(Msg::LastActivity, Align::Left),
        ]
    } else {
        vec![
            column(Msg::Session, Align::Left),
            column(Msg::Project, Align::Left),
            column(Msg::Models, Align::Left),
            column(Msg::Input, Align::Right),
            column(Msg::Output, Align::Right),
            column(Msg::Reasoning, Align::Right),
            column(Msg::CacheRead, Align::Right),
            column(Msg::TotalTokens, Align::Right),
            column(Msg::CostUsd, Align::Right),
            column(Msg::LastActivity, Align::Left),
            column(Msg::ActiveSpan, Align::Right),
        ]
    }
}

fn period_row(
    period: &str,
    project: Option<&ProjectSummary>,
    models: &[String],
    totals: &TokenTotals,
    compact: bool,
    show_project: bool,
    no_cost: bool,
) -> Vec<String> {
    let mut row = vec![period.to_string()];
    if show_project {
        row.push(project.map(project_name).unwrap_or_else(|| "-".to_string()));
    }
    row.push(format_models(models));
    row.push(format_count(totals.input_tokens));
    row.push(format_count(totals.output_tokens));
    if !compact {
        row.push(format_count(totals.reasoning_output_tokens));
        row.push(format_count(totals.cache_read_tokens));
        row.push(format_count(totals.total_tokens));
    }
    if !no_cost {
        row.push(format_cost(totals.estimated_cost_usd));
    }
    row
}

fn daily_source_row(row: &DailyReportRow) -> Vec<String> {
    vec![
        row.date.clone(),
        row.conversation_count.to_string(),
        format_models_inline(&row.models_used),
        format_token_compact(row.totals.input_tokens),
        format_token_compact(row.totals.cache_read_tokens),
        format_token_compact(row.totals.output_tokens),
        format_token_compact(row.totals.reasoning_output_tokens),
        format_token_compact(row.totals.total_tokens),
        format_cost(row.totals.estimated_cost_usd),
        format_notes(&row.notes),
    ]
}

fn daily_summary_row(row: &DailyReportRow, compact: bool) -> Vec<String> {
    let mut cells = vec![
        format_daily_date(&row.date),
        format_models(&row.models_used),
        format_count(row.totals.input_tokens),
        format_count(row.totals.output_tokens),
    ];
    if !compact {
        cells.push(format_count(row.totals.cache_creation_tokens));
        cells.push(format_count(row.totals.cache_read_tokens));
        cells.push(format_count(row.totals.total_tokens));
    }
    cells.push(format_cost(row.totals.estimated_cost_usd));
    cells
}

fn unified_row(
    row: &UnifiedRow,
    compact: bool,
    is_agent_breakdown: bool,
    no_cost: bool,
) -> Vec<String> {
    let period = if is_agent_breakdown {
        String::new()
    } else {
        row.period.clone()
    };
    let agent_name = match row.agent {
        UnifiedAgent::All => Msg::All.text().to_string(),
        _ => row.agent.display_name(),
    };
    let agent = if is_agent_breakdown {
        format!("- {agent_name}")
    } else {
        agent_name
    };
    let models = if row.agent_breakdowns.is_empty() {
        format_models(&row.models_used)
    } else {
        String::new()
    };
    let mut cells = vec![
        period,
        agent,
        models,
        format_token_compact(row.totals.input_tokens),
        format_token_compact(row.totals.output_tokens),
    ];
    if !compact {
        cells.push(format_cache_cell(row.totals.cache_creation_tokens));
        cells.push(format_cache_cell(row.totals.cache_read_tokens));
        cells.push(format_token_compact(table_total_tokens(
            row.totals.input_tokens,
            row.totals.output_tokens,
            row.totals.cache_creation_tokens,
            row.totals.cache_read_tokens,
        )));
    }
    if !no_cost {
        cells.push(format_cost(row.totals.estimated_cost_usd));
    }
    cells
}

fn unified_total_row(totals: &TokenTotals, compact: bool, no_cost: bool) -> Vec<String> {
    let mut cells = vec![
        Msg::Total.text().to_string(),
        String::new(),
        String::new(),
        format_token_compact(totals.input_tokens),
        format_token_compact(totals.output_tokens),
    ];
    if !compact {
        cells.push(format_cache_cell(totals.cache_creation_tokens));
        cells.push(format_cache_cell(totals.cache_read_tokens));
        cells.push(format_token_compact(table_total_tokens(
            totals.input_tokens,
            totals.output_tokens,
            totals.cache_creation_tokens,
            totals.cache_read_tokens,
        )));
    }
    if !no_cost {
        cells.push(format_cost(totals.estimated_cost_usd));
    }
    cells
}

fn focused_row(row: &UnifiedRow, compact: bool, no_cost: bool) -> Vec<String> {
    let mut cells = vec![
        row.period.clone(),
        format_models(&row.models_used),
        format_token_compact(row.totals.input_tokens),
        format_token_compact(row.totals.output_tokens),
    ];
    if !compact {
        cells.push(format_cache_cell(row.totals.cache_creation_tokens));
        cells.push(format_cache_cell(row.totals.cache_read_tokens));
        cells.push(format_token_compact(table_total_tokens(
            row.totals.input_tokens,
            row.totals.output_tokens,
            row.totals.cache_creation_tokens,
            row.totals.cache_read_tokens,
        )));
    }
    if !no_cost {
        cells.push(format_cost(row.totals.estimated_cost_usd));
    }
    cells
}

fn focused_total_row(totals: &TokenTotals, compact: bool, no_cost: bool) -> Vec<String> {
    let mut cells = vec![
        Msg::Total.text().to_string(),
        String::new(),
        format_token_compact(totals.input_tokens),
        format_token_compact(totals.output_tokens),
    ];
    if !compact {
        cells.push(format_cache_cell(totals.cache_creation_tokens));
        cells.push(format_cache_cell(totals.cache_read_tokens));
        cells.push(format_token_compact(table_total_tokens(
            totals.input_tokens,
            totals.output_tokens,
            totals.cache_creation_tokens,
            totals.cache_read_tokens,
        )));
    }
    if !no_cost {
        cells.push(format_cost(totals.estimated_cost_usd));
    }
    cells
}

fn period_total_row(
    totals: &TokenTotals,
    compact: bool,
    show_project: bool,
    no_cost: bool,
) -> Vec<String> {
    let mut row = vec![Msg::Total.text().to_string()];
    if show_project {
        row.push(String::new());
    }
    row.push(String::new());
    row.push(format_count(totals.input_tokens));
    row.push(format_count(totals.output_tokens));
    if !compact {
        row.push(format_count(totals.reasoning_output_tokens));
        row.push(format_count(totals.cache_read_tokens));
        row.push(format_count(totals.total_tokens));
    }
    if !no_cost {
        row.push(format_cost(totals.estimated_cost_usd));
    }
    row
}

fn daily_summary_total_row(totals: &TokenTotals, compact: bool) -> Vec<String> {
    let mut cells = vec![
        Msg::Total.text().to_string(),
        String::new(),
        format_count(totals.input_tokens),
        format_count(totals.output_tokens),
    ];
    if !compact {
        cells.push(format_count(totals.cache_creation_tokens));
        cells.push(format_count(totals.cache_read_tokens));
        cells.push(format_count(totals.total_tokens));
    }
    cells.push(format_cost(totals.estimated_cost_usd));
    cells
}

fn daily_source_total_row(
    totals: &TokenTotals,
    conversation_count: usize,
    notes: &ReportNotes,
) -> Vec<String> {
    vec![
        Msg::TotalUpper.text().to_string(),
        conversation_count.to_string(),
        String::new(),
        format_token_compact(totals.input_tokens),
        format_token_compact(totals.cache_read_tokens),
        format_token_compact(totals.output_tokens),
        format_token_compact(totals.reasoning_output_tokens),
        format_token_compact(totals.total_tokens),
        format_cost(totals.estimated_cost_usd),
        format_notes(notes),
    ]
}

fn session_total_row(totals: &TokenTotals, compact: bool) -> Vec<String> {
    if compact {
        vec![
            Msg::Total.text().to_string(),
            String::new(),
            String::new(),
            format_count(totals.input_tokens),
            format_count(totals.output_tokens),
            format_cost(totals.estimated_cost_usd),
            String::new(),
        ]
    } else {
        vec![
            Msg::Total.text().to_string(),
            String::new(),
            String::new(),
            format_count(totals.input_tokens),
            format_count(totals.output_tokens),
            format_count(totals.reasoning_output_tokens),
            format_count(totals.cache_read_tokens),
            format_count(totals.total_tokens),
            format_cost(totals.estimated_cost_usd),
            String::new(),
        ]
    }
}

fn append_breakdowns(
    rows: &mut Vec<Vec<String>>,
    breakdowns: &[ModelCostBreakdown],
    compact: bool,
    show_project: bool,
    no_cost: bool,
) {
    for item in breakdowns {
        let label = format!("\u{2514}\u{2500} {}:{}", item.source, item.model);
        let mut row = vec![label];
        if show_project {
            row.push(String::new());
        }
        row.push(String::new());
        row.push(format_count(item.input_tokens));
        row.push(format_count(item.output_tokens));
        if !compact {
            row.push(format_count(item.reasoning_output_tokens));
            row.push(format_count(item.cache_read_tokens));
            row.push(format_count(item.total_tokens));
        }
        if !no_cost {
            row.push(format_cost(item.estimated_cost_usd));
        }
        rows.push(row);
    }
}

fn append_unified_breakdowns(
    rows: &mut Vec<Vec<String>>,
    breakdowns: &[ModelCostBreakdown],
    compact: bool,
    no_cost: bool,
) {
    for item in breakdowns {
        let mut row = vec![
            String::new(),
            String::new(),
            format!("- {}", format_model_name(&item.model)),
            format_token_compact(item.input_tokens),
            format_token_compact(item.output_tokens),
        ];
        if !compact {
            row.push(format_cache_cell(item.cache_creation_tokens));
            row.push(format_cache_cell(item.cache_read_tokens));
            row.push(format_token_compact(table_total_tokens(
                item.input_tokens,
                item.output_tokens,
                item.cache_creation_tokens,
                item.cache_read_tokens,
            )));
        }
        if !no_cost {
            row.push(format_cost(item.estimated_cost_usd));
        }
        rows.push(row);
    }
}

fn append_focused_breakdowns(
    rows: &mut Vec<Vec<String>>,
    breakdowns: &[ModelCostBreakdown],
    compact: bool,
    no_cost: bool,
) {
    for item in breakdowns {
        let mut row = vec![
            String::new(),
            format!("- {}", format_model_name(&item.model)),
            format_token_compact(item.input_tokens),
            format_token_compact(item.output_tokens),
        ];
        if !compact {
            row.push(format_cache_cell(item.cache_creation_tokens));
            row.push(format_cache_cell(item.cache_read_tokens));
            row.push(format_token_compact(table_total_tokens(
                item.input_tokens,
                item.output_tokens,
                item.cache_creation_tokens,
                item.cache_read_tokens,
            )));
        }
        if !no_cost {
            row.push(format_cost(item.estimated_cost_usd));
        }
        rows.push(row);
    }
}

fn append_daily_source_breakdowns(rows: &mut Vec<Vec<String>>, breakdowns: &[ModelCostBreakdown]) {
    for item in breakdowns {
        rows.push(vec![
            format!("\u{2514}\u{2500} {}", format_model_name(&item.model)),
            String::new(),
            item.source.clone(),
            format_token_compact(item.input_tokens),
            format_token_compact(item.cache_read_tokens),
            format_token_compact(item.output_tokens),
            format_token_compact(item.reasoning_output_tokens),
            format_token_compact(item.total_tokens),
            format_cost(item.estimated_cost_usd),
            String::new(),
        ]);
    }
}

fn append_daily_summary_breakdowns(
    rows: &mut Vec<Vec<String>>,
    breakdowns: &[ModelCostBreakdown],
    compact: bool,
) {
    for item in breakdowns {
        let mut cells = vec![
            format!(
                "\u{2514}\u{2500} {}:{}",
                item.source,
                format_model_name(&item.model)
            ),
            String::new(),
            format_count(item.input_tokens),
            format_count(item.output_tokens),
        ];
        if !compact {
            cells.push(format_count(item.cache_creation_tokens));
            cells.push(format_count(item.cache_read_tokens));
            cells.push(format_count(item.total_tokens));
        }
        cells.push(format_cost(item.estimated_cost_usd));
        rows.push(cells);
    }
}

fn render_table(columns: &[Column], rows: &[Vec<String>]) -> String {
    render_table_styled(columns, rows, None)
}

fn style_unified_source_labels(
    mut table: String,
    report: &UnifiedReport,
    color_mode: ColorMode,
) -> String {
    if !color_mode.enabled() {
        return table;
    }
    for source in &report.detected {
        let label = format!("- {}", UnifiedAgent::Source(*source).display_name());
        let styled = style(&label).with(source_color(*source)).to_string();
        table = table.replace(&label, &styled);
    }
    table
}

#[derive(Clone, Copy)]
struct TableStyle {
    color_mode: ColorMode,
    accent: Option<Color>,
    notes_dim: bool,
    dim_placeholders: bool,
}

fn render_table_styled(
    columns: &[Column],
    rows: &[Vec<String>],
    style_options: Option<TableStyle>,
) -> String {
    if rows.is_empty() {
        return Msg::Empty.text().to_string();
    }

    let mut widths = columns
        .iter()
        .map(|column| UnicodeWidthStr::width(column.header.text()))
        .collect::<Vec<_>>();
    for row in rows {
        for (idx, cell) in row.iter().enumerate() {
            if idx < widths.len() {
                let max_line_width = cell_lines(cell)
                    .iter()
                    .map(|line| UnicodeWidthStr::width(line.as_str()))
                    .max()
                    .unwrap_or_default();
                widths[idx] = widths[idx].max(max_line_width);
            }
        }
    }
    fit_widths(columns, &mut widths, terminal_width());

    let dim_placeholders =
        style_options.is_some_and(|style| style.dim_placeholders && style.color_mode.enabled());
    let mut out = String::new();
    push_border(&mut out, '\u{250C}', '\u{252C}', '\u{2510}', &widths);
    push_row(
        &mut out,
        columns,
        &columns
            .iter()
            .map(|column| column.header.text().to_string())
            .collect::<Vec<_>>(),
        &widths,
        style_options.and_then(|style| style.header_style()),
        dim_placeholders,
    );
    push_border(&mut out, '\u{251C}', '\u{253C}', '\u{2524}', &widths);
    for (idx, row) in rows.iter().enumerate() {
        let is_total = is_total_row(row);
        let row_style = style_options.and_then(|style| style.row_style(is_total));
        push_row(&mut out, columns, row, &widths, row_style, dim_placeholders);
        let is_last = idx + 1 == rows.len();
        if is_last {
            push_border(&mut out, '\u{2514}', '\u{2534}', '\u{2518}', &widths);
        } else if rows.get(idx + 1).is_some_and(|next| is_total_row(next)) {
            push_border_with(
                &mut out, '\u{255E}', '\u{256A}', '\u{2561}', '\u{2550}', &widths,
            );
        } else {
            push_border(&mut out, '\u{251C}', '\u{253C}', '\u{2524}', &widths);
        }
    }
    out
}

fn push_border(out: &mut String, left: char, sep: char, right: char, widths: &[usize]) {
    push_border_with(out, left, sep, right, '\u{2500}', widths);
}

fn push_border_with(
    out: &mut String,
    left: char,
    sep: char,
    right: char,
    fill: char,
    widths: &[usize],
) {
    out.push(left);
    for (idx, width) in widths.iter().enumerate() {
        out.push_str(&repeat_char(fill, width + 2));
        if idx + 1 == widths.len() {
            out.push(right);
        } else {
            out.push(sep);
        }
    }
    out.push('\n');
}

fn is_total_row(row: &[String]) -> bool {
    row.first()
        .is_some_and(|cell| cell == Msg::TotalUpper.text() || cell == Msg::Total.text())
}

fn table_total_tokens(
    input_tokens: i64,
    output_tokens: i64,
    cache_creation_tokens: i64,
    cache_read_tokens: i64,
) -> i64 {
    input_tokens
        .saturating_add(output_tokens)
        .saturating_add(cache_creation_tokens)
        .saturating_add(cache_read_tokens)
}

/// Renders unified/focused cache token cells: `0` means the source reported no
/// data for this metric, so it is shown as a `-` placeholder instead.
fn format_cache_cell(tokens: i64) -> String {
    if tokens == 0 {
        "-".to_string()
    } else {
        format_token_compact(tokens)
    }
}

fn push_row(
    out: &mut String,
    columns: &[Column],
    row: &[String],
    widths: &[usize],
    row_style: Option<RowStyle>,
    dim_placeholders: bool,
) {
    let split_cells = widths
        .iter()
        .enumerate()
        .map(|(idx, _)| cell_lines(row.get(idx).map(String::as_str).unwrap_or_default()))
        .collect::<Vec<_>>();
    let height = split_cells.iter().map(Vec::len).max().unwrap_or(1);
    for line_idx in 0..height {
        out.push('\u{2502}');
        for (idx, width) in widths.iter().enumerate() {
            let raw = split_cells
                .get(idx)
                .and_then(|lines| lines.get(line_idx))
                .map(String::as_str)
                .unwrap_or_default();
            let clipped = shorten(raw, *width);
            let align = columns
                .get(idx)
                .map(|column| column.align)
                .unwrap_or(Align::Left);
            let dim_placeholder =
                dim_placeholders && clipped == "-" && matches!(align, Align::Right);
            out.push(' ');
            push_styled_padded(
                out,
                &clipped,
                *width,
                align,
                row_style,
                idx,
                dim_placeholder,
            );
            out.push(' ');
            out.push('\u{2502}');
        }
        out.push('\n');
    }
}

#[derive(Clone, Copy)]
struct RowStyle {
    color: Option<Color>,
    bold: bool,
    notes_dim: bool,
}

impl TableStyle {
    fn header_style(self) -> Option<RowStyle> {
        self.color_mode.enabled().then_some(RowStyle {
            color: self.accent,
            bold: true,
            notes_dim: false,
        })
    }

    fn row_style(self, is_total: bool) -> Option<RowStyle> {
        if !(is_total && self.color_mode.enabled()) {
            return None;
        }
        Some(RowStyle {
            color: self.accent,
            bold: true,
            notes_dim: self.notes_dim,
        })
    }
}

fn push_styled_padded(
    out: &mut String,
    value: &str,
    width: usize,
    align: Align,
    row_style: Option<RowStyle>,
    column_idx: usize,
    dim_placeholder: bool,
) {
    let len = UnicodeWidthStr::width(value);
    let padding = width.saturating_sub(len);
    let (left, right) = match align {
        Align::Left => (String::new(), " ".repeat(padding)),
        Align::Right => (" ".repeat(padding), String::new()),
    };
    out.push_str(&left);
    if row_style.is_some() || dim_placeholder {
        let mut content = style(value);
        if let Some(row_style) = row_style {
            if let Some(color) = row_style.color {
                content = content.with(color);
            }
            if row_style.bold {
                content = content.bold();
            }
            if row_style.notes_dim && column_idx + 1 == 10 {
                content = content.dim();
            }
        }
        if dim_placeholder {
            content = content.dim();
        }
        let _ = write!(out, "{content}");
    } else {
        out.push_str(value);
    }
    out.push_str(&right);
}

fn fit_widths(columns: &[Column], widths: &mut [usize], terminal_width: usize) {
    let min_widths = columns
        .iter()
        .enumerate()
        .map(|(idx, column)| match (idx, column.header, column.align) {
            (_, Msg::Models, _) => 12,
            (0, _, _) => 8,
            (_, _, Align::Right) => 10,
            _ => 8,
        })
        .collect::<Vec<_>>();

    while table_width(widths) > terminal_width {
        let Some((idx, _)) = widths
            .iter()
            .enumerate()
            .filter(|(idx, width)| {
                matches!(columns[*idx].align, Align::Left) && **width > min_widths[*idx]
            })
            .max_by_key(|(_, width)| **width)
        else {
            break;
        };
        widths[idx] -= 1;
    }
}

fn table_width(widths: &[usize]) -> usize {
    widths.iter().sum::<usize>() + (widths.len() * 3) + 1
}

fn cell_lines(value: &str) -> Vec<String> {
    let lines = value.lines().map(str::to_string).collect::<Vec<_>>();
    if lines.is_empty() {
        vec![String::new()]
    } else {
        lines
    }
}

fn format_notes(notes: &ReportNotes) -> String {
    let mut labels = Vec::new();
    if notes.unpriced {
        labels.push(Msg::Unpriced.text());
    }
    if notes.reason_not_reported {
        labels.push(Msg::ReasonNotReported.text());
    }
    labels.join("; ")
}

fn column(header: Msg, align: Align) -> Column {
    Column { header, align }
}

fn compact_mode(force_compact: bool) -> bool {
    force_compact || terminal_width() < COMPACT_THRESHOLD
}

fn format_models(models: &[String]) -> String {
    if models.is_empty() {
        return "-".to_string();
    }
    let models = models
        .iter()
        .map(|model| format_model_name(model))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let mut lines = models
        .iter()
        .take(MAX_MODELS_DISPLAYED)
        .map(|model| format!("- {}", shorten(model, 30)))
        .collect::<Vec<_>>();
    if models.len() > MAX_MODELS_DISPLAYED {
        lines.push(copy::more_models(models.len() - MAX_MODELS_DISPLAYED));
    }
    lines.join("\n")
}

fn format_models_inline(models: &[String]) -> String {
    if models.is_empty() {
        return "-".to_string();
    }
    models
        .iter()
        .map(|model| format_model_name(model))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>()
        .join(", ")
}

fn format_daily_date(date: &str) -> String {
    let Some((year, month_day)) = date.split_once('-') else {
        return date.to_string();
    };
    if month_day.len() != 5 {
        return date.to_string();
    }
    format!("{year}\n{month_day}")
}

fn format_model_name(model: &str) -> String {
    let (prefix, model) = model
        .strip_prefix("[pi] ")
        .map(|model| ("[pi] ", model))
        .unwrap_or(("", model));
    let model = model.strip_prefix("anthropic/").unwrap_or(model);
    let Some(model) = model.strip_prefix("claude-") else {
        return format!("{prefix}{model}");
    };

    let parts = model.split('-').collect::<Vec<_>>();
    if parts.len() > 2 && parts.last().is_some_and(|part| is_yyyymmdd(part)) {
        format!("{}{}", prefix, parts[..parts.len() - 1].join("-"))
    } else {
        format!("{prefix}{model}")
    }
}

fn is_yyyymmdd(value: &str) -> bool {
    value.len() == 8 && value.chars().all(|ch| ch.is_ascii_digit())
}

fn project_name(project: &ProjectSummary) -> String {
    project
        .project_ref
        .as_ref()
        .filter(|value| !value.trim().is_empty())
        .cloned()
        .unwrap_or_else(|| project.project_label.clone())
}

fn shorten(value: &str, max_width: usize) -> String {
    if UnicodeWidthStr::width(value) <= max_width {
        return value.to_string();
    }
    let content_width = if max_width <= 3 {
        max_width
    } else {
        max_width - 3
    };
    let mut width = 0;
    let mut clipped = String::new();
    for ch in value.chars() {
        let next_width = UnicodeWidthChar::width(ch).unwrap_or(0);
        if width + next_width > content_width {
            break;
        }
        clipped.push(ch);
        width += next_width;
    }
    if max_width > 3 {
        clipped.push_str("...");
    }
    clipped
}

fn repeat_char(ch: char, count: usize) -> String {
    std::iter::repeat_n(ch, count).collect()
}

fn terminal_width() -> usize {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|value| value.parse().ok())
        .or_else(detected_terminal_width)
        .unwrap_or(120)
        .max(60)
}

pub(crate) fn source_color(source: SourceKind) -> Color {
    match source {
        SourceKind::Codex => Color::Cyan,
        SourceKind::Claude => Color::Magenta,
        SourceKind::Opencode => Color::Green,
        SourceKind::Antigravity => Color::Blue,
        SourceKind::AntigravityIde => Color::DarkBlue,
        SourceKind::AntigravityApp => Color::Magenta,
        SourceKind::KimiCode => Color::Yellow,
        SourceKind::Pi => Color::Red,
        SourceKind::Omp => Color::DarkMagenta,
        SourceKind::Cindy => Color::Rgb {
            r: 194,
            g: 65,
            b: 12,
        },
        SourceKind::Grok => Color::DarkCyan,
        SourceKind::Zcode => Color::DarkYellow,
        SourceKind::DeepseekHarness => Color::DarkBlue,
    }
}

fn env_flag(key: &str) -> bool {
    std::env::var(key)
        .map(|value| {
            let value = value.trim();
            !value.is_empty()
                && !value.eq_ignore_ascii_case("0")
                && !value.eq_ignore_ascii_case("false")
                && !value.eq_ignore_ascii_case("no")
                && !value.eq_ignore_ascii_case("off")
        })
        .unwrap_or(false)
}

#[cfg(not(test))]
fn stdout_is_terminal() -> bool {
    use std::io::IsTerminal;
    std::io::stdout().is_terminal()
}

#[cfg(test)]
fn stdout_is_terminal() -> bool {
    false
}

#[cfg(not(test))]
fn stderr_is_terminal() -> bool {
    use std::io::IsTerminal;
    std::io::stderr().is_terminal()
}

#[cfg(test)]
fn stderr_is_terminal() -> bool {
    false
}

#[cfg(not(test))]
fn detected_terminal_width() -> Option<usize> {
    crossterm::terminal::size()
        .ok()
        .map(|(width, _)| width as usize)
}

#[cfg(test)]
fn detected_terminal_width() -> Option<usize> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::i18n::{Language, with_language};
    use crate::query::reports::PeriodKind;

    #[test]
    fn paired_tables_use_display_width_and_never_shorten_numeric_cells() {
        let mut numeric_rows = Vec::new();
        for language in [Language::English, Language::Chinese] {
            with_language(language, || {
                let number = format_count(i64::MAX);
                let columns = [
                    column(Msg::Project, Align::Left),
                    column(Msg::Input, Align::Right),
                ];
                let rows = vec![
                    vec!["用户/中文项目 e\u{301}".to_string(), number.clone()],
                    vec![Msg::Total.text().to_string(), number.clone()],
                ];
                let mut widths = [40, number.len()];
                fit_widths(&columns, &mut widths, 20);
                assert_eq!(widths[1], number.len());
                let table = render_table(&columns, &rows);
                assert_eq!(table.matches(&number).count(), 2, "{table}");
                assert!(
                    table.contains('╞') && table.contains('╪') && table.contains('╡'),
                    "{table}"
                );
                let lines = table.lines().collect::<Vec<_>>();
                let width = UnicodeWidthStr::width(lines[0]);
                assert!(
                    lines
                        .iter()
                        .all(|line| UnicodeWidthStr::width(*line) == width),
                    "{table}"
                );
                assert_eq!(shorten("中文abcdef", 7), "中文...");
                assert_eq!(shorten("中", 1), "");
                numeric_rows.push(number);
            });
        }
        assert_eq!(numeric_rows[0], numeric_rows[1]);
    }

    #[test]
    fn paired_notes_model_overflow_and_empty_labels_preserve_external_values() {
        for (language, empty, unpriced, reason, more) in [
            (
                Language::English,
                "No usage data",
                "unpriced",
                "reason not reported",
                "more",
            ),
            (
                Language::Chinese,
                "没有符合",
                "未定价",
                "未报告推理用量",
                "个模型",
            ),
        ] {
            with_language(language, || {
                assert!(render_daily_table(&[], None, false, false, false).contains(empty));
                let notes = format_notes(&ReportNotes {
                    unpriced: true,
                    reason_not_reported: true,
                });
                assert!(notes.contains(unpriced) && notes.contains(reason));
                let models = format_models(&[
                    "模型a".into(),
                    "模型b".into(),
                    "模型c".into(),
                    "模型d".into(),
                ]);
                assert!(
                    models.contains("模型a") && models.contains(more),
                    "{models}"
                );
            });
        }
    }

    #[test]
    fn render_empty_table_is_actionable() {
        assert!(render_daily_table(&[], None, false, false, false).contains("No usage data"));
    }

    #[test]
    fn count_format_uses_grouping() {
        assert_eq!(format_count(1234567), "1,234,567");
    }

    #[test]
    fn cost_format_uses_two_decimals() {
        assert_eq!(format_cost(12.345), "$12.35");
    }

    #[test]
    fn token_compact_format_uses_short_units() {
        assert_eq!(format_token_compact(978_050), "978.05K");
        assert_eq!(format_token_compact(5_370_000), "5.37M");
        assert_eq!(format_token_compact(40_330_000_000), "40.33B");
    }

    #[test]
    fn usage_table_uses_box_borders_and_total_row() {
        let totals = TokenTotals {
            input_tokens: 1234,
            cache_creation_tokens: 111,
            output_tokens: 56,
            reasoning_output_tokens: 7,
            cache_read_tokens: 890,
            total_tokens: 2298,
            estimated_cost_usd: 3.5,
        };
        let row = DailyReportRow {
            date: "2026-05-05".to_string(),
            source: None,
            project: None,
            totals: totals.clone(),
            models_used: vec![
                "claude-sonnet-4-20250514".to_string(),
                "gpt-5.4".to_string(),
            ],
            model_breakdowns: Vec::new(),
            conversation_count: 1,
            notes: ReportNotes::default(),
        };

        let table = render_daily_summary_table(&[row], Some(&totals), false, ColorMode::Never);

        assert!(table.contains('\u{250C}'));
        assert!(table.contains("Cache Create"));
        assert!(table.contains("Cache Read"));
        assert!(table.contains("Total Tokens"));
        assert!(table.contains("- sonnet-4"));
        assert!(table.contains("Total"));
        assert!(table.contains("$3.50"));
        assert!(!table.contains("Reasoning"));
    }

    #[test]
    fn daily_summary_table_uses_ccusage_style_columns_and_grouped_counts() {
        let totals = TokenTotals {
            input_tokens: 978_050,
            cache_creation_tokens: 333_333,
            cache_read_tokens: 5_370_000,
            output_tokens: 40_330_000_000,
            reasoning_output_tokens: 12_345,
            total_tokens: 40_336_693_728,
            estimated_cost_usd: 3.5,
        };
        let row = DailyReportRow {
            date: "2026-05-05".to_string(),
            source: None,
            project: None,
            totals: totals.clone(),
            models_used: vec!["gpt-5.4".to_string()],
            model_breakdowns: Vec::new(),
            conversation_count: 1,
            notes: ReportNotes::default(),
        };

        let table = render_daily_summary_table(&[row], Some(&totals), false, ColorMode::Never);

        assert!(table.contains("Cache Create"));
        assert!(table.contains("Cache Read"));
        assert!(table.contains("Total Tokens"));
        assert!(table.contains("Cost (USD)"));
        assert!(table.contains("2026"));
        assert!(table.contains("05-05"));
        assert!(!table.contains("2026-05-05"));
        assert!(table.contains("333,333"));
        assert!(table.contains("5,370,000"));
        assert!(table.contains("40,336,693,728"));
        assert!(!table.contains("Conv"));
        assert!(!table.contains("Reasoning"));
        assert!(!table.contains("Notes"));
        assert!(!table.contains("978.05K"));
    }

    #[test]
    fn unified_table_renders_all_agent_rows_and_detected_title() {
        let codex = UnifiedRow {
            period: "2026-05-05".to_string(),
            agent: UnifiedAgent::Source(SourceKind::Codex),
            totals: TokenTotals {
                input_tokens: 10,
                output_tokens: 2,
                total_tokens: 12,
                estimated_cost_usd: 0.10,
                ..TokenTotals::default()
            },
            models_used: vec!["gpt-5".to_string()],
            agent_breakdowns: Vec::new(),
            model_breakdowns: vec![ModelCostBreakdown {
                source: "codex".to_string(),
                model: "gpt-5".to_string(),
                input_tokens: 10,
                output_tokens: 2,
                total_tokens: 12,
                estimated_cost_usd: 0.10,
                ..ModelCostBreakdown::default()
            }],
        };
        let claude = UnifiedRow {
            period: "2026-05-05".to_string(),
            agent: UnifiedAgent::Source(SourceKind::Claude),
            totals: TokenTotals {
                input_tokens: 20,
                output_tokens: 3,
                total_tokens: 23,
                estimated_cost_usd: 0.20,
                ..TokenTotals::default()
            },
            models_used: vec!["claude-sonnet-4".to_string()],
            agent_breakdowns: Vec::new(),
            model_breakdowns: Vec::new(),
        };
        let report = UnifiedReport {
            kind: PeriodKind::Daily,
            rows: vec![UnifiedRow {
                period: "2026-05-05".to_string(),
                agent: UnifiedAgent::All,
                totals: TokenTotals {
                    input_tokens: 30,
                    output_tokens: 5,
                    total_tokens: 35,
                    estimated_cost_usd: 0.30,
                    ..TokenTotals::default()
                },
                models_used: vec!["gpt-5".to_string(), "claude-sonnet-4".to_string()],
                agent_breakdowns: vec![codex, claude],
                model_breakdowns: Vec::new(),
            }],
            detected: vec![SourceKind::Codex, SourceKind::Claude],
        };

        let table = render_unified_table(&report, false, false, ColorMode::Never);

        assert!(table.contains("Coding (Agent) CLI Usage Report - Daily"));
        assert!(table.contains("Detected: Codex, Claude"));
        assert!(table.contains("Agent"));
        assert!(table.contains("All"));
        assert!(table.contains("- Codex"));
        assert!(table.contains("- Claude"));
        assert!(table.contains("- gpt-5"));
        assert_eq!(table.matches("2026-05-05").count(), 1);
        assert!(table.contains("Total"));
        assert!(table.contains("$0.30"));
    }

    #[test]
    fn unified_table_uses_visible_token_total_compact_units_and_total_separator() {
        let totals = TokenTotals {
            input_tokens: 4_255_236,
            output_tokens: 1_062_665,
            cache_creation_tokens: 7_847_755,
            cache_read_tokens: 134_614_939,
            reasoning_output_tokens: 76_820,
            total_tokens: 147_857_415,
            estimated_cost_usd: 285.86,
        };
        assert_eq!(
            table_total_tokens(
                totals.input_tokens,
                totals.output_tokens,
                totals.cache_creation_tokens,
                totals.cache_read_tokens,
            ),
            147_780_595
        );
        let row = UnifiedRow {
            period: "2026-07-17".to_string(),
            agent: UnifiedAgent::All,
            totals: totals.clone(),
            models_used: vec!["gpt-5.6-sol".to_string()],
            agent_breakdowns: Vec::new(),
            model_breakdowns: Vec::new(),
        };
        let table = render_table(
            &unified_columns(Msg::Date, false, false),
            &[
                unified_row(&row, false, false, false),
                unified_total_row(&totals, false, false),
            ],
        );

        for value in ["4.26M", "1.06M", "7.85M", "134.61M", "147.78M"] {
            assert!(table.contains(value), "missing {value} in:\n{table}");
        }
        assert!(
            !table.contains("147.86M"),
            "hidden reasoning leaked into:\n{table}"
        );
        assert!(!table.contains("147,857,415"));
        assert!(table.contains('\u{255E}'));
        assert!(table.contains('\u{2550}'));
        assert!(table.contains('\u{2561}'));
    }

    #[test]
    fn daily_source_table_uses_lightweight_daily_columns() {
        let totals = TokenTotals {
            input_tokens: 978_050,
            cache_creation_tokens: 333_333,
            cache_read_tokens: 5_370_000,
            output_tokens: 40_330,
            reasoning_output_tokens: 12_000,
            total_tokens: 6_733_713,
            estimated_cost_usd: 3.5,
        };
        let row = DailyReportRow {
            date: "2026-05-05".to_string(),
            source: Some("codex".to_string()),
            project: None,
            totals: totals.clone(),
            models_used: vec![
                "claude-sonnet-4-20250514".to_string(),
                "gpt-5.4".to_string(),
            ],
            model_breakdowns: Vec::new(),
            conversation_count: 2,
            notes: ReportNotes {
                unpriced: false,
                reason_not_reported: true,
            },
        };

        let table = render_daily_source_table(&[row], Some(&totals));

        assert!(table.contains("Conv"));
        assert!(table.contains("Cache"));
        assert!(table.contains("Reason"));
        assert!(table.contains("All"));
        assert!(table.contains("Notes"));
        assert!(table.contains("reason not reported"));
        assert!(table.contains("978.05K"));
        assert!(table.contains("5.37M"));
        assert!(table.contains("sonnet-4, gpt-5.4") || table.contains("gpt-5.4, sonnet-4"));
        assert!(table.contains("TOTAL"));
    }

    fn unified_cache_row(cache_creation: i64, cache_read: i64) -> UnifiedRow {
        UnifiedRow {
            period: "2026-07-21".to_string(),
            agent: UnifiedAgent::All,
            totals: TokenTotals {
                input_tokens: 1_000,
                output_tokens: 2_000,
                cache_creation_tokens: cache_creation,
                cache_read_tokens: cache_read,
                total_tokens: 3_000 + cache_creation + cache_read,
                ..TokenTotals::default()
            },
            models_used: vec!["gpt-5.6-sol".to_string()],
            agent_breakdowns: Vec::new(),
            model_breakdowns: Vec::new(),
        }
    }

    #[test]
    fn cache_cell_renders_placeholder_for_zero_and_compact_otherwise() {
        assert_eq!(format_cache_cell(0), "-");
        assert_eq!(format_cache_cell(333_333), "333.33K");
        assert_eq!(format_cache_cell(5_370_000), "5.37M");
    }

    #[test]
    fn unified_zero_cache_cells_render_placeholder_and_nonzero_stay_compact() {
        let zero = unified_cache_row(0, 0);
        let cells = unified_row(&zero, false, false, false);
        assert_eq!(cells[5], "-");
        assert_eq!(cells[6], "-");
        assert_ne!(cells[7], "-", "Total Tokens keeps the visible-channel sum");
        let total_cells = unified_total_row(&zero.totals, false, false);
        assert_eq!(total_cells[5], "-");
        assert_eq!(total_cells[6], "-");
        let focused_cells = focused_row(&zero, false, false);
        assert_eq!(focused_cells[4], "-");
        assert_eq!(focused_cells[5], "-");

        let nonzero = unified_cache_row(7_847_755, 134_614_939);
        let cells = unified_row(&nonzero, false, false, false);
        assert_eq!(cells[5], "7.85M");
        assert_eq!(cells[6], "134.61M");

        let table = render_table_styled(
            &unified_columns(Msg::Date, false, false),
            &[
                unified_row(&zero, false, false, false),
                unified_total_row(&zero.totals, false, false),
            ],
            Some(TableStyle {
                color_mode: ColorMode::Never,
                accent: None,
                notes_dim: false,
                dim_placeholders: true,
            }),
        );
        assert!(!table.contains("\u{1b}["), "no ANSI in:\n{table}");
        assert!(table.contains(" - "), "missing placeholder in:\n{table}");
    }

    #[test]
    fn unified_table_always_color_bolds_header_total_and_dims_placeholders() {
        let zero = unified_cache_row(0, 0);
        let table = render_table_styled(
            &unified_columns(Msg::Date, false, false),
            &[
                unified_row(&zero, false, false, false),
                unified_total_row(&zero.totals, false, false),
            ],
            Some(TableStyle {
                color_mode: ColorMode::Always,
                accent: None,
                notes_dim: false,
                dim_placeholders: true,
            }),
        );
        assert!(table.contains("\u{1b}[1m"), "missing bold in:\n{table}");
        assert!(table.contains("\u{1b}[2m"), "missing dim in:\n{table}");

        let report = UnifiedReport {
            kind: PeriodKind::Daily,
            rows: vec![zero],
            detected: vec![SourceKind::Codex],
        };
        let always = render_unified_table(&report, false, false, ColorMode::Always);
        assert!(always.contains("\u{1b}[1m"));
        let never = render_unified_table(&report, false, false, ColorMode::Never);
        assert!(!never.contains("\u{1b}["));
    }

    #[test]
    fn focused_table_ansi_styles_follow_color_mode() {
        let report = UnifiedReport {
            kind: PeriodKind::Daily,
            rows: vec![unified_cache_row(0, 0)],
            detected: vec![SourceKind::Codex],
        };
        let always =
            render_focused_table(&report, SourceKind::Codex, false, false, ColorMode::Always);
        assert!(always.contains("\u{1b}[1m"), "missing bold in:\n{always}");
        assert!(always.contains("\u{1b}[2m"), "missing dim in:\n{always}");
        let never =
            render_focused_table(&report, SourceKind::Codex, false, false, ColorMode::Never);
        assert!(!never.contains("\u{1b}["), "no ANSI in:\n{never}");
        assert!(never.contains(" - "), "missing placeholder in:\n{never}");
    }

    #[test]
    fn daily_source_table_can_force_ansi_styles() {
        let totals = TokenTotals {
            input_tokens: 1,
            total_tokens: 1,
            ..TokenTotals::default()
        };
        let row = DailyReportRow {
            date: "2026-05-05".to_string(),
            source: Some("codex".to_string()),
            project: None,
            totals: totals.clone(),
            models_used: vec!["gpt-5.4".to_string()],
            model_breakdowns: Vec::new(),
            conversation_count: 1,
            notes: ReportNotes::default(),
        };

        let title = render_source_title(SourceKind::Codex, "Codex daily usage", ColorMode::Always);
        let table = render_daily_source_table_styled(
            SourceKind::Codex,
            &[row],
            Some(&totals),
            ColorMode::Always,
        );

        assert!(title.contains("\u{1b}["));
        assert!(table.contains("\u{1b}["));
        assert!(
            render_source_title(SourceKind::Codex, "Codex daily usage", ColorMode::Never)
                .contains("Codex daily usage")
        );
        assert!(
            !render_daily_source_table_styled(SourceKind::Codex, &[], None, ColorMode::Never)
                .contains("\u{1b}[")
        );
    }
}
