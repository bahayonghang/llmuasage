use chrono::DateTime;
use gpui::{
    AnyElement, Context, Div, FontWeight, KeyDownEvent, Role, ScrollHandle, Stateful, Window, div,
    prelude::*, px, rgb, text,
};
use llmusage::{ReportTimezone, query::LogRecord};

use super::{Detail, RecordPage, State, Step, Workbench};
use crate::{
    model::{LoadError, records::PAGE_SIZE},
    prefs::Preferences,
    readings::{cost, grouped},
    theme::Sky,
    workbench::filters::action,
};

fn status(id: &'static str, label: impl Into<String>) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .role(Role::Status)
        .aria_label(label.clone())
        .child(label)
}

fn timestamp(row: &LogRecord, timezone: &ReportTimezone) -> String {
    let Ok(at) = DateTime::parse_from_rfc3339(&row.event_at) else {
        return row.event_at.clone();
    };
    let format = "%Y-%m-%d %H:%M:%S %:z";
    match timezone {
        ReportTimezone::Iana(zone) => at.with_timezone(zone).format(format).to_string(),
        ReportTimezone::Fixed(zone) => at.with_timezone(zone).format(format).to_string(),
        ReportTimezone::Utc => at.to_utc().format(format).to_string(),
        ReportTimezone::Local => at.with_timezone(&chrono::Local).format(format).to_string(),
    }
}

fn subtotal(page: &RecordPage, p: Preferences, sky: Sky) -> Div {
    let totals = &page.position.selection.totals;
    let events = totals.event_count as u64;
    let priced = totals.priced_records as u64;
    let tokens = grouped(totals.total_tokens as u64);
    let sessions = grouped(totals.session_count as u64);
    let records = grouped(events);
    let main = if p.english {
        format!("{tokens} tokens · {records} records · {sessions} sessions")
    } else {
        format!("{tokens} Token · {records} 条记录 · {sessions} 个会话")
    };
    let fees = format!(
        "{} {} · {} {}/{}",
        p.tr("已知费用", "Known cost"),
        cost(totals.cost_usd, priced, events, p.english),
        p.tr("已计价", "Priced"),
        grouped(priced),
        records,
    );
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .child(
            status("records-subtotal", main)
                .text_size(px(16.))
                .font_weight(FontWeight::SEMIBOLD),
        )
        .child(div().text_color(rgb(sky.secondary)).child(text!(fees)))
}

fn scroll_with_keys(handle: &ScrollHandle, key: &str) -> bool {
    let mut offset = handle.offset();
    match key {
        "left" => offset.x += px(80.),
        "right" => offset.x -= px(80.),
        "up" => offset.y += px(48.),
        "down" => offset.y -= px(48.),
        "pageup" => offset.y += handle.bounds().size.height,
        "pagedown" => offset.y -= handle.bounds().size.height,
        _ => return false,
    }
    handle.set_offset(offset);
    true
}

fn row_order(index: usize) -> isize {
    100 + 2 * index as isize
}

impl Workbench {
    pub(in crate::workbench) fn render_records(
        &mut self,
        sky: Sky,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = &mut self.records;
        let p = self.prefs;
        let mut content = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .gap(px(12.));
        if let Some((step, error)) = state.error {
            let changed = error == LoadError::Changed;
            let mut message = error.message(p).to_owned();
            if state.page.is_some() {
                message.push_str(p.tr(" 显示上次结果。", " Showing stale results."));
            }
            let label = if changed {
                p.tr("重新加载第一页", "Reload first page")
            } else {
                p.tr("重试", "Retry")
            };
            content = content.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(status("records-error", message).flex_1().min_w_0())
                    .child(
                        action("records-retry", label, 90, false, sky)
                            .on_click(cx.listener(move |this, _, _, cx| this.browse(step, cx))),
                    ),
            );
        }
        if state.loading.is_some() {
            content = content.child(status(
                "records-loading",
                if state.page.is_some() {
                    p.tr("正在更新用量记录…", "Updating records…")
                } else {
                    p.tr("正在读取用量记录…", "Loading records…")
                },
            ));
        }
        if !state.trail.is_empty() {
            content = content.child(state.breadcrumbs(p, sky, cx));
        }
        let Some(page) = &state.page else {
            if !state.explorer.show_rows() {
                // Keep the focused mode control mounted during an asynchronous undo.
                content = content.child(state.explorer.controls(p, sky, cx));
            }
            return content.into_any_element();
        };
        if page.rows.is_empty() {
            let message = if self.scope.has_constraints() || !state.trail.is_empty() {
                p.tr(
                    "没有符合筛选条件的记录。",
                    "No records match these filters.",
                )
            } else {
                p.tr(
                    "还没有用量记录。同步后请刷新。",
                    "No usage recorded. Refresh after syncing.",
                )
            };
            return content
                .child(status("records-empty", message))
                .into_any_element();
        }
        content = content
            .child(subtotal(page, p, sky))
            .child(state.explorer.controls(p, sky, cx));
        if !state.explorer.show_rows() {
            return content
                .child(
                    state
                        .explorer
                        .render(&page.position.selection, p, sky, compact, window, cx),
                )
                .into_any_element();
        }
        // Keep the same handles across refreshes. Tab brings the entire row into
        // view even if the pointer has scrolled to a different part of the table.
        for index in state.focus.len()..page.rows.len() {
            let focus = cx.focus_handle().tab_index(row_order(index)).tab_stop(true);
            let subscription = cx.on_focus(&focus, window, move |this, _, cx| {
                this.records.scroll.scroll_to_item(index + 1);
                cx.notify();
            });
            state.focus.push((focus, subscription));
        }
        let pager = state.page_controls(page, p, sky, cx);
        let mut table = div()
            .id("records-table")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_scroll()
            .track_scroll(&state.scroll)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let state = &this.records;
                let target = state
                    .detail
                    .as_ref()
                    .filter(|d| {
                        state.focus[d.index].0.is_focused(window)
                            && !event.keystroke.modifiers.shift
                    })
                    .map_or(&state.scroll, |detail| &detail.scroll);
                if scroll_with_keys(target, &event.keystroke.key) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }));
        let widths = Columns::new(page);
        table = table.child(widths.header(p, sky));
        for (index, row) in page.rows.iter().enumerate() {
            let detail = state.detail.as_ref().filter(|d| d.index == index);
            let mut entry = div()
                .id(("record-entry", index))
                .min_w(px(widths.minimum))
                .border_b_1()
                .border_color(rgb(sky.divider))
                .child(widths.row(state, index, row, p, sky, cx));
            if let Some(detail) = detail {
                entry = entry.child(detail.render(row, p, sky, compact, cx));
            }
            table = table.child(entry);
        }
        content.child(pager).child(table).into_any_element()
    }
}

impl State {
    fn page_controls(
        &self,
        page: &RecordPage,
        p: Preferences,
        sky: Sky,
        cx: &Context<Workbench>,
    ) -> Div {
        let number = self.history.len() + 1;
        let count = page.position.selection.totals.event_count as usize;
        let pages = count.div_ceil(PAGE_SIZE as usize);
        let first = (number - 1) * PAGE_SIZE as usize + 1;
        let last = first + page.rows.len() - 1;
        let label = if p.english {
            format!("Page {number} / {pages} · {first}–{last} / {count}")
        } else {
            format!("第 {number} / {pages} 页 · {first}–{last} / {count}")
        };
        let mut bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(status("records-page", label));
        for (step, enabled, id, name, order) in [
            (
                Step::Previous,
                number > 1,
                "records-prev",
                p.tr("上一页", "Previous page"),
                91,
            ),
            (
                Step::Next,
                page.has_next(),
                "records-next",
                p.tr("下一页", "Next page"),
                92,
            ),
        ] {
            if enabled {
                bar = bar.child(action(id, name, order, false, sky).on_click(cx.listener(
                    move |this, _, window, cx| {
                        if !this.records.navigating() {
                            window.focus(&this.records.focus[0].0, cx);
                            this.browse(step, cx);
                        }
                    },
                )));
            }
        }
        bar
    }
}

struct Columns {
    ordinal: f32,
    tokens: f32,
    cost: f32,
    minimum: f32,
}

impl Columns {
    fn new(page: &RecordPage) -> Self {
        let mut tokens: f32 = 96.;
        let mut cost: f32 = 124.;
        for row in &page.rows {
            let digits = row
                .total_tokens
                .unsigned_abs()
                .checked_ilog10()
                .unwrap_or(0);
            tokens = tokens.max((digits + digits / 3 + 2) as f32 * 8.);
            if row.pricing_status != "unpriced" && row.cost_with_cache_usd >= 1_000. {
                cost = cost.max((row.cost_with_cache_usd.log10().floor() as f32 + 13.) * 8.);
            }
        }
        let digits = page.position.selection.totals.event_count.ilog10() + 1;
        let ordinal = (digits as f32 * 8. + 20.).max(44.);
        Self {
            ordinal,
            tokens,
            cost,
            minimum: 696. + ordinal + tokens + cost,
        }
    }

    fn header(&self, p: Preferences, sky: Sky) -> Div {
        div()
            .flex()
            .items_center()
            .min_w(px(self.minimum))
            .h(px(36.))
            .px(px(12.))
            .gap(px(8.))
            .text_color(rgb(sky.secondary))
            .child(div().w(px(self.ordinal)).child("#"))
            .child(div().w(px(212.)).child(p.tr("时间", "Time")))
            .child(div().w(px(96.)).child(p.tr("来源", "Source")))
            .child(div().flex_1().child(p.tr("模型", "Model")))
            .child(
                div()
                    .w(px(self.tokens))
                    .text_right()
                    .child(p.tr("Token", "Tokens")),
            )
            .child(
                div()
                    .w(px(self.cost))
                    .text_right()
                    .child(p.tr("费用 · USD", "Cost · USD")),
            )
            .child(div().w(px(100.)).child(p.tr("会话", "Session")))
            .child(div().w(px(96.)).child(p.tr("项目", "Project")))
    }

    fn row(
        &self,
        state: &State,
        index: usize,
        row: &LogRecord,
        p: Preferences,
        sky: Sky,
        cx: &Context<Workbench>,
    ) -> Stateful<Div> {
        let expanded = state.detail.as_ref().is_some_and(|d| d.index == index);
        let number = state.history.len() * PAGE_SIZE as usize + index + 1;
        let verb = if expanded {
            p.tr("收起记录", "Collapse record")
        } else {
            p.tr("展开记录", "Expand record")
        };
        let tokens = grouped(row.total_tokens as u64);
        let amount = cost(
            Some(row.cost_with_cache_usd),
            u64::from(row.pricing_status != "unpriced"),
            1,
            p.english,
        );
        let label = format!(
            "{verb} {number} · {} · {} · {tokens} {} · {amount}",
            row.source,
            row.model,
            p.tr("Token", "tokens")
        );
        let at = timestamp(
            row,
            &state.page.as_ref().unwrap().position.selection.timezone,
        );
        let missing = p.tr("未提供", "Not provided");
        let session = row
            .session_label
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or(row.session_id.as_deref().filter(|s| !s.trim().is_empty()))
            .unwrap_or(missing);
        let project = row
            .project_label
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(missing);
        div()
            .id(("record-row", index))
            .role(Role::Button)
            .aria_label(label)
            .aria_expanded(expanded)
            .track_focus(&state.focus[index].0)
            .flex()
            .items_center()
            .h(px(44.))
            .px(px(10.))
            .gap(px(8.))
            .border_2()
            .border_color(gpui::transparent_black())
            .rounded(px(4.))
            .when(expanded, |el| {
                el.bg(rgb(sky.input_wash)).text_color(rgb(sky.input))
            })
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(sky.input_wash)).text_color(rgb(sky.input)))
            .focus(move |s| s.border_color(rgb(sky.focus)))
            .on_click(cx.listener(move |this, _, window, cx| this.toggle_record(index, window, cx)))
            .child(
                div()
                    .w(px(self.ordinal))
                    .child(format!("{} {number}", if expanded { "−" } else { "+" })),
            )
            .child(div().w(px(212.)).font_family("Consolas").child(at))
            .child(div().w(px(96.)).truncate().child(row.source.clone()))
            .child(div().flex_1().min_w_0().truncate().child(row.model.clone()))
            .child(
                div()
                    .w(px(self.tokens))
                    .font_family("Consolas")
                    .text_right()
                    .child(tokens),
            )
            .child(
                div()
                    .w(px(self.cost))
                    .font_family("Consolas")
                    .text_right()
                    .child(amount),
            )
            .child(div().w(px(100.)).truncate().child(session.to_owned()))
            .child(div().w(px(96.)).truncate().child(project.to_owned()))
    }
}

impl Detail {
    fn render(
        &self,
        row: &LogRecord,
        p: Preferences,
        sky: Sky,
        compact: bool,
        cx: &Context<Workbench>,
    ) -> Div {
        let index = self.index;
        let mut lines = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .items_start()
            .whitespace_nowrap()
            .gap(px(4.))
            .child(text!(format!(
                "{} · {}",
                p.tr("事件 ID", "Event ID"),
                row.event_key
            )))
            .child(text!(format!(
                "{} · {} {} · {} · {}",
                row.event_at,
                row.total_tokens,
                p.tr("Token", "tokens"),
                row.source,
                row.model
            )))
            .child(text!(format!(
                "{} {} · {} {} · {} {} · {} {} · {} {}",
                p.tr("输入", "Input"),
                row.input_tokens,
                p.tr("输出", "Output"),
                row.output_tokens,
                p.tr("缓存读取", "Cache read"),
                row.cache_read_tokens,
                p.tr("缓存创建", "Cache creation"),
                row.cache_creation_tokens,
                p.tr("推理输出", "Reasoning output"),
                row.reasoning_output_tokens,
            )));
        let pricing = if row.pricing_status == "unpriced" {
            p.tr("未计价：没有可用的价格。", "Unpriced: no price available.")
                .to_owned()
        } else {
            let source = if row.pricing_status == "source_reported" {
                p.tr("来源报告", "Source reported")
            } else {
                p.tr("目录估算", "Catalog estimate")
            };
            format!(
                "{} · {source} · {} USD",
                p.tr("已计价", "Priced"),
                row.cost_with_cache_usd
            )
        };
        lines = lines.child(text!(pricing));
        match &self.archive {
            None => lines = lines.child(text!(p.tr("正在读取原文…", "Loading raw record…"))),
            Some(Ok(None)) => {
                lines = lines.child(text!(p.tr("未留存原文。", "Raw record was not retained.")))
            }
            Some(Ok(Some(raw))) => {
                lines = lines.child(div().font_family("Consolas").child(text!(raw.clone())))
            }
            Some(Err(error)) => {
                lines = lines.child(text!(format!(
                    "{} · {}",
                    p.tr("原文读取失败", "Archive read failed"),
                    error.message(p)
                )));
            }
        }
        for (n, (label, value)) in [
            (p.tr("会话", "Session"), &row.session_label),
            (p.tr("会话 ID", "Session ID"), &row.session_id),
            (p.tr("项目", "Project"), &row.project_label),
            (p.tr("项目路径", "Project path"), &row.project_path),
            (p.tr("项目 ID", "Project ID"), &row.project_hash),
            (p.tr("项目引用", "Project reference"), &row.project_ref),
            (p.tr("路径哈希", "Path hash"), &row.path_hash),
            (
                p.tr("来源路径哈希", "Source path hash"),
                &row.source_path_hash,
            ),
            (p.tr("计价来源", "Pricing source"), &row.pricing_source),
            (p.tr("费率", "Rates"), &row.pricing_rate),
        ]
        .into_iter()
        .enumerate()
        {
            if let Some(value) = value.as_ref().filter(|s| !s.is_empty()) {
                lines = lines.child(text!(
                    id = ("record-field", n),
                    format!("{label} · {value}")
                ));
            }
        }
        let mut detail = div().bg(rgb(sky.rail)).rounded(px(8.)).p(px(12.));
        if matches!(self.archive, Some(Err(_))) {
            detail = detail.child(
                div().flex().child(
                    action(
                        "record-retry",
                        p.tr("重试原文", "Retry archive"),
                        row_order(index) + 1,
                        false,
                        sky,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.records.detail = None;
                        this.toggle_record(index, window, cx);
                    })),
                ),
            );
        }
        detail.child(
            div()
                .id(("record-detail", index))
                .flex()
                .items_start()
                .max_h(px(if compact { 168. } else { 216. }))
                .overflow_scroll()
                .track_scroll(&self.scroll)
                .child(lines),
        )
    }
}
