use chrono::DateTime;
use gpui::{
    AccessibleAction, AnyElement, Context, Div, FontWeight, KeyDownEvent, Role, ScrollHandle,
    Stateful, Window, div, prelude::*, px, rgb, text,
};
use llmusage::{ReportTimezone, query::LogRecord};

use super::{Detail, RecordPage, State, Step, Workbench};
use crate::{
    model::{LoadError, records::PAGE_SIZE},
    prefs::Preferences,
    readings::{cost, grouped},
    theme::Sky,
    workbench::{
        controls::{Reveal, Unavailable},
        icon::Icon,
        live_status,
    },
};

fn timestamp(row: &LogRecord, timezone: &ReportTimezone) -> String {
    let Ok(at) = DateTime::parse_from_rfc3339(&row.event_at) else {
        return row.event_at.clone();
    };
    local_time(at, timezone, "%Y-%m-%d %H:%M:%S %:z")
}

pub(super) fn local_time(
    at: DateTime<chrono::FixedOffset>,
    timezone: &ReportTimezone,
    format: &str,
) -> String {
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
        let suffix = |count: i64| if count == 1 { "" } else { "s" };
        format!(
            "{tokens} token{} · {records} record{} · {sessions} session{}",
            suffix(totals.total_tokens),
            suffix(totals.event_count),
            suffix(totals.session_count)
        )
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
            live_status("records-subtotal", main)
                .text_size(crate::theme::type_size(16.))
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

fn row_accessibility_label(
    row: &LogRecord,
    number: usize,
    expanded: bool,
    timezone: &ReportTimezone,
    p: Preferences,
) -> String {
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
    let at = timestamp(row, timezone);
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
    format!(
        "{verb} {number} · {} · {} · {tokens} {} · {amount} · {at} · {session} · {project}",
        row.source,
        row.model,
        p.unit(row.total_tokens as u64, "Token", "token", "tokens")
    )
}

fn detail_token_summary(row: &LogRecord, p: Preferences) -> String {
    format!(
        "{} · {} {} · {}",
        row.source,
        row.total_tokens,
        p.unit(row.total_tokens as u64, "Token", "token", "tokens"),
        row.model
    )
}

impl Workbench {
    pub(in crate::workbench) fn render_records(
        &mut self,
        sky: Sky,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let width = window.viewport_size().width
            - sky.metrics.rail(self.collapsed(window))
            - px(12.)
            - sky.metrics.gap(if compact { 12. } else { 20. }) * 2.;
        let reflow = sky.metrics.text(540.) > width;
        // Leave the tabs or the pager above the nested scroll viewport. A
        // focused row should not move the preceding controls under the header.
        let gap = sky.metrics.gap(12.);
        let available =
            self.sheet_scroll.bounds().size.height - sky.metrics.target() - gap * 2. - px(4.);
        let panel_height = |limit: f32, preceding: gpui::Pixels| {
            (available - preceding)
                .max(sky.metrics.target() * 4.)
                .min(sky.metrics.text(limit))
        };
        let state = &mut self.records;
        let p = self.prefs;
        let mut content = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .gap(sky.metrics.gap(12.))
            .when(reflow, |panel| panel.flex_none());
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
                    .child(live_status("records-error", message).flex_1().min_w_0())
                    .child(
                        sky.primary("records-retry", label, state.retry.handle(39, cx))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.records.explorer.focus_mode(window, cx);
                                this.browse(step, cx);
                            })),
                    ),
            );
        }
        if state.loading.is_some() {
            content = content.child(live_status(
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
            // During undo and reload the disabled tab holds focus only until
            // a page or a retry action arrives. Never expose live tabs without rows.
            if state.result_focused(window) || state.retry.is_focused(window) {
                if state.navigating() {
                    state.explorer.focus_mode(window, cx);
                    content = content.child(state.explorer.controls(true, p, sky, cx));
                } else if state.error.is_some() {
                    window.focus(state.retry.handle(39, cx), cx);
                }
            }
            return content.into_any_element();
        };
        if page.rows.is_empty() {
            if state.result_focused(window) {
                window.focus(&self.scope_focus, cx);
            }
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
                .child(live_status("records-empty", message))
                .into_any_element();
        }
        content = content.child(subtotal(page, p, sky));
        let tabs = state.explorer.controls(state.navigating(), p, sky, cx);
        let tab_focus = state.explorer.reveal_tab(&self.reveal);
        let tabs = Reveal::child(tabs, tab_focus.then_some(0), &self.sheet_scroll);
        if !state.explorer.show_rows() {
            if state.explorer.reveal_chart(&self.reveal) {
                self.sheet_scroll.scroll_to_bottom();
            }
            let chart = state
                .explorer
                .render(&page.position.selection, p, sky, width, window, cx);
            return content
                .child(tabs)
                .child(chart.when(reflow, |panel| {
                    panel.flex_none().h(panel_height(264., px(0.)))
                }))
                .into_any_element();
        }
        // Keep the same handles across refreshes. Tab brings the entire row into
        // view even if the pointer has scrolled to a different part of the table.
        for index in state.focus.len()..page.rows.len() {
            let focus = cx.focus_handle().tab_index(row_order(index)).tab_stop(true);
            let subscription = cx.on_focus(&focus, window, move |this, _, cx| {
                this.records.scroll.scroll_to_item(index);
                cx.notify();
            });
            state.focus.push((focus, subscription));
        }
        // At large type the sheet scrolls as well as the table. Reveal the
        // enclosing viewport on focus changes without pinning manual scrolling.
        if let Some(index) = state
            .focus
            .iter()
            .position(|(focus, _)| self.reveal.targets(focus))
        {
            self.sheet_scroll.scroll_to_bottom();
            state.scroll.scroll_to_item(index);
        }
        let pager = state.page_controls(page, p, sky, compact, cx);
        let pager_focus = self.reveal.targets(state.previous.handle(91, cx))
            || self.reveal.targets(state.next.handle(92, cx));
        content = content.child(Reveal::child(
            div()
                .flex()
                .flex_wrap()
                .flex_shrink_0()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(tabs)
                .child(pager),
            pager_focus.then_some(1),
            &self.sheet_scroll,
        ));
        let widths = Columns::new(page, f32::from(width), sky);
        content = content.child(widths.header(p, sky));
        let mut table = div()
            .id("records-table")
            .role(Role::Group)
            .aria_label(p.tr("事件明细", "Events"))
            .accessibility_id("records-table")
            .on_action(
                cx.listener(|view, _: &crate::workbench::Dismiss, window, cx| {
                    if let Some(index) = view.records.detail.as_ref().map(|d| d.index) {
                        view.toggle_record(index, window, cx);
                        cx.stop_propagation();
                    } else {
                        cx.propagate();
                    }
                }),
            )
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .when(reflow, |table| {
                table
                    .flex_none()
                    .h(panel_height(220., sky.metrics.text(48.) + gap))
            })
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
        for (index, row) in page.rows.iter().enumerate() {
            let detail = state.detail.as_ref().filter(|d| d.index == index);
            let mut entry = div()
                .id(("record-entry", index))
                .w_full()
                .child(widths.row(state, index, row, p, sky, cx));
            if let Some(detail) = detail {
                entry = entry.child(detail.render(
                    row,
                    &page.position.selection.timezone,
                    p,
                    sky,
                    gpui::size(width, px(if compact { 168. } else { 216. })),
                    cx,
                ));
            }
            table = table.child(entry);
        }
        content.child(table).into_any_element()
    }
}

impl State {
    fn row_expanded(&self, index: usize) -> bool {
        self.detail.as_ref().is_some_and(|d| d.index == index)
    }

    fn result_focused(&self, window: &Window) -> bool {
        self.explorer.result_focused(window)
            || self.previous.is_focused(window)
            || self.next.is_focused(window)
            || self.focus.iter().any(|(row, _)| row.is_focused(window))
    }

    fn page_controls(
        &self,
        page: &RecordPage,
        p: Preferences,
        sky: Sky,
        compact: bool,
        cx: &Context<Workbench>,
    ) -> Div {
        let number = self.history.len() + 1;
        let count = page.position.selection.totals.event_count as usize;
        let pages = count.div_ceil(PAGE_SIZE as usize);
        let first = (number - 1) * PAGE_SIZE as usize + 1;
        let last = first + page.rows.len() - 1;
        let label = if compact {
            format!("{number} / {pages}")
        } else if p.english {
            format!("Page {number} / {pages} · {first}–{last} / {count}")
        } else {
            format!("第 {number} / {pages} 页 · {first}–{last} / {count}")
        };
        let mut bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(live_status("records-page", label));
        for (step, enabled, id, name, order, focus) in [
            (
                Step::Previous,
                number > 1,
                "records-prev",
                p.tr("上一页", "Previous page"),
                91,
                &self.previous,
            ),
            (
                Step::Next,
                page.has_next(),
                "records-next",
                p.tr("下一页", "Next page"),
                92,
                &self.next,
            ),
        ] {
            let icon = if step == Step::Next {
                Icon::Next
            } else {
                Icon::Previous
            };
            if enabled && !self.navigating() {
                bar = bar.child(
                    sky.chrome(crate::platform::EffectiveMaterial::Solid, 50)
                        .button(id, name, icon, compact)
                        .track_focus(focus.handle(order, cx))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if !this.records.navigating() {
                                window.focus(&this.records.focus[0].0, cx);
                                this.browse(step, cx);
                            }
                        })),
                );
            } else {
                bar = bar.child(Unavailable::pager(
                    div()
                        .id(id)
                        .accessibility_id(id)
                        .aria_label(name)
                        .h(sky.metrics.target())
                        .min_w(sky.metrics.target())
                        .px(px(10.))
                        .flex()
                        .flex_shrink_0()
                        .items_center()
                        .justify_center()
                        .gap(px(8.))
                        .child(icon.draw())
                        .when(!compact, |el| el.child(name)),
                    self.navigating(),
                    compact,
                    sky,
                ));
            }
        }
        bar
    }
}

struct Columns {
    wide: bool,
    stacked: bool,
    ratio: f32,
    ordinal: f32,
    tokens: f32,
    cost: f32,
}

impl Columns {
    fn new(page: &RecordPage, available: f32, sky: Sky) -> Self {
        let ratio = f32::from(sky.metrics.text(1.)).max(1.);
        let available = available / ratio;
        let mut tokens: f32 = 80.;
        let mut amount: f32 = 104.;
        for row in &page.rows {
            tokens = tokens.max(grouped(row.total_tokens as u64).len() as f32 * 8.);
            if row.pricing_status != "unpriced" {
                amount =
                    amount.max(cost(Some(row.cost_with_cache_usd), 1, 1, true).len() as f32 * 8.);
            }
        }
        let wide = available >= 780. + tokens + amount;
        let ordinal = if wide {
            (page.position.selection.totals.event_count.to_string().len() as f32 * 8. + 24.)
                .max(44.)
        } else {
            20.
        };
        Self {
            wide,
            stacked: available < 364. + tokens + amount,
            ratio,
            ordinal,
            tokens,
            cost: amount,
        }
    }

    // One template for the header and every row. Only model gets the remaining space.
    fn cells(&self, is_data: bool, values: [String; 7], sky: Sky) -> Div {
        let [at, source, model, tokens, amount, session, project] = values;
        if self.stacked {
            let mut fields = div().flex().flex_col().flex_1().min_w_0();
            let count = if is_data {
                fields = fields
                    .child(div().font_family(sky.numbers).child(at))
                    .child(div().truncate().child(model));
                format!("{tokens} Token")
            } else {
                fields = fields.child(format!("{at} · {model}"));
                tokens
            };
            // The header and rows wrap at the same width. Keep the trailing
            // edge of each amount fixed, even when it gets a line to itself.
            let number = |value: String, width: f32| {
                div()
                    .flex_shrink_0()
                    .max_w_full()
                    .w(px(width * self.ratio))
                    .text_right()
                    .when(is_data, |el| el.font_family(sky.numbers))
                    .child(value)
            };
            return fields.child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(px(12.))
                    .child(number(count, self.tokens + 48.))
                    .child(number(amount, self.cost)),
            );
        }
        let cell = |value: String, width: f32| {
            div()
                .flex_shrink_0()
                .w(px(width * self.ratio))
                .truncate()
                .child(value)
        };
        let numeric = |value, width| {
            cell(value, width)
                .text_right()
                .when(is_data, |el| el.font_family(sky.numbers))
        };
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(12.))
            .child(
                cell(at, if self.wide { 212. } else { 156. })
                    .when(is_data, |el| el.font_family(sky.numbers)),
            )
            .when(self.wide, |line| line.child(cell(source, 80.)))
            .child(div().flex_1().min_w_0().truncate().child(model))
            .child(numeric(tokens, self.tokens))
            .child(numeric(amount, self.cost))
            .when(self.wide, |line| {
                line.child(cell(session, 100.).ml(px(12.)))
                    .child(cell(project, 88.))
            })
    }

    fn header(&self, p: Preferences, sky: Sky) -> Stateful<Div> {
        let time = p.tr("时间", "Time");
        let model = p.tr("模型", "Model");
        let tokens = p.tr("Token", "Tokens");
        let fees = p.tr("费用 · USD", "Cost · USD");
        let source = p.tr("来源", "Source");
        let session = p.tr("会话", "Session");
        let project = p.tr("项目", "Project");
        let name = if self.wide {
            format!("# · {time} · {source} · {model} · {tokens} · {fees} · {session} · {project}")
        } else {
            format!("{time} · {model} · {tokens} · {fees}")
        };
        div()
            .id("records-header")
            .accessibility_id("records-header")
            .role(Role::Row)
            .aria_label(name)
            .flex()
            .items_center()
            .flex_shrink_0()
            .min_h(sky.metrics.text(36.))
            .px(px(12.))
            .gap(px(12.))
            .text_color(rgb(sky.secondary))
            .font_weight(FontWeight::SEMIBOLD)
            .bg(rgb(sky.rail))
            .rounded(px(4.))
            .child(
                div()
                    .w(px(self.ordinal * self.ratio))
                    .when(self.wide, |el| el.child("#").text_right()),
            )
            .child(self.cells(
                false,
                [time, source, model, tokens, fees, session, project].map(str::to_owned),
                sky,
            ))
    }

    fn row(
        &self,
        state: &State,
        index: usize,
        row: &LogRecord,
        p: Preferences,
        sky: Sky,
        cx: &Context<Workbench>,
    ) -> AnyElement {
        let busy = state.navigating();
        let expanded = state.row_expanded(index);
        let number = state.history.len() * PAGE_SIZE as usize + index + 1;
        let tokens = grouped(row.total_tokens as u64);
        let amount = cost(
            Some(row.cost_with_cache_usd),
            u64::from(row.pricing_status != "unpriced"),
            1,
            p.english,
        );
        let timezone = &state.page.as_ref().unwrap().position.selection.timezone;
        let at = timestamp(row, timezone);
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
        let label = row_accessibility_label(row, number, expanded, timezone, p);
        let time = if self.wide {
            at
        } else {
            at.split_once(" +")
                .or_else(|| at.split_once(" -"))
                .map_or(at.as_str(), |pair| pair.0)
                .to_owned()
        };
        let button = div()
            .id(("record-row", index))
            .accessibility_id(format!("event-row-{index}"))
            .role(Role::Button)
            .aria_label(label)
            .aria_expanded(expanded)
            .track_focus(&state.focus[index].0.clone().tab_stop(!busy))
            .flex()
            .items_center()
            .min_h(sky.metrics.row())
            .when(self.stacked, |el| el.py(sky.metrics.gap(8.)))
            .px(px(10.))
            .gap(px(12.))
            .border_2()
            .border_color(gpui::transparent_black())
            .rounded(px(4.))
            .when(expanded, |el| {
                el.bg(rgb(sky.input_wash)).text_color(rgb(sky.input))
            })
            .focus(move |s| sky.focus_outline(s))
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .w(px(self.ordinal * self.ratio))
                    .child(
                        if busy {
                            Icon::Waiting
                        } else if expanded {
                            Icon::Down
                        } else {
                            Icon::Next
                        }
                        .draw(),
                    )
                    .when(self.wide, |el| {
                        el.child(div().font_family(sky.numbers).child(number.to_string()))
                    }),
            )
            .child(self.cells(
                true,
                [
                    time,
                    row.source.clone(),
                    row.model.clone(),
                    tokens,
                    amount,
                    session.to_owned(),
                    project.to_owned(),
                ],
                sky,
            ));
        if busy {
            return Unavailable(
                button.text_color(rgb(sky.secondary)).cursor_not_allowed(),
                true,
            )
            .into_any_element();
        }
        // UIA 对有展开状态的行发送 Expand/Collapse，而不是 Click。只接收当前
        // 可用的动作，执行时再核对状态，避免重绘前重复送达的同一请求反向切换。
        let action = if expanded {
            AccessibleAction::Collapse
        } else {
            AccessibleAction::Expand
        };
        let view = cx.weak_entity();
        button
            .on_a11y_action(action, move |_, window, cx| {
                let _ = view.update(cx, |this, cx| {
                    if this.records.row_expanded(index) == expanded {
                        this.toggle_record(index, window, cx);
                    }
                });
            })
            .hover(move |s| s.bg(rgb(sky.rail)).text_color(rgb(sky.ink)))
            .active(move |s| {
                s.bg(rgb(sky.input_wash))
                    .text_color(rgb(sky.input))
                    .border_color(rgb(sky.focus))
            })
            .on_click(cx.listener(move |this, _, window, cx| this.toggle_record(index, window, cx)))
            .into_any_element()
    }
}

impl Detail {
    fn render(
        &self,
        row: &LogRecord,
        timezone: &ReportTimezone,
        p: Preferences,
        sky: Sky,
        panel: gpui::Size<gpui::Pixels>,
        cx: &Context<Workbench>,
    ) -> Div {
        let index = self.index;
        let padding = px(12.);
        let title = p.tr("事件详情", "Event details");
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
        let mut lines = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .items_start()
            .whitespace_nowrap()
            .gap(px(4.))
            .child(
                // 操作提示按可见宽度换行，不跟随可横滚的原文和长标识符撑宽。
                div()
                    .w(panel.width - padding * 2.)
                    .flex()
                    .flex_wrap()
                    .whitespace_normal()
                    .items_center()
                    .gap(px(4.))
                    .gap_x(px(16.))
                    .child(sky.section(title))
                    .child(div().text_color(rgb(sky.secondary)).child(text!(p.tr(
                        "方向键滚动 · Esc 收起",
                        "Arrow keys to scroll · Esc to collapse"
                    )))),
            )
            .child(text!(format!(
                "{} · {}",
                timestamp(row, timezone),
                row.event_at
            )))
            .child(text!(pricing))
            .child(text!(format!(
                "{} · {}",
                p.tr("事件 ID", "Event ID"),
                row.event_key
            )))
            .child(text!(detail_token_summary(row, p)))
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
        match &self.archive {
            None => lines = lines.child(text!(p.tr("正在读取原文…", "Loading raw record…"))),
            Some(Ok(None)) => {
                lines = lines.child(text!(p.tr("未留存原文。", "Raw record was not retained.")))
            }
            Some(Ok(Some(raw))) => {
                lines = lines.child(div().font_family(sky.numbers).child(text!(raw.clone())))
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
            if let Some(value) = value.as_ref().filter(|s| !s.trim().is_empty()) {
                lines = lines.child(text!(
                    id = ("record-field", n),
                    format!("{label} · {value}")
                ));
            }
        }
        let mut detail = div().bg(rgb(sky.rail)).rounded(px(8.)).p(padding);
        if matches!(self.archive, Some(Err(_))) {
            detail = detail.child(
                div().flex().child(
                    sky.chrome(crate::platform::EffectiveMaterial::Solid, 50)
                        .button(
                            "record-retry",
                            p.tr("重试原文", "Retry archive"),
                            Icon::Refresh,
                            false,
                        )
                        .track_focus(self.retry.handle(row_order(index) + 1, cx))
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
                .role(Role::Group)
                .aria_label(title)
                .accessibility_id("record-detail")
                .flex()
                .items_start()
                .max_h(panel.height)
                .overflow_scroll()
                .track_scroll(&self.scroll)
                .child(lines),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        model::{
            Cancel, Reader,
            records::{Drill, Request},
        },
        scope::Scope,
    };
    use llmusage::{Fixture, SeedEvent};

    #[test]
    fn preferences_unit_distinguishes_english_singular_and_plural() {
        let en = Preferences {
            english: true,
            ..Default::default()
        };
        let zh = Preferences {
            english: false,
            ..Default::default()
        };
        assert_eq!(en.unit(0, "Token", "token", "tokens"), "tokens");
        assert_eq!(en.unit(1, "Token", "token", "tokens"), "token");
        assert_eq!(en.unit(2, "Token", "token", "tokens"), "tokens");
        assert_eq!(zh.unit(0, "Token", "token", "tokens"), "Token");
        assert_eq!(zh.unit(1, "Token", "token", "tokens"), "Token");
        assert_eq!(zh.unit(2, "Token", "token", "tokens"), "Token");
    }

    #[test]
    fn record_row_and_detail_use_singular_token_for_one_in_english() -> anyhow::Result<()> {
        let fixture = Fixture::new()?;
        for (idx, count) in [(0, 0_i64), (1, 1), (2, 2)] {
            fixture.seed_event(SeedEvent {
                event_key: &format!("evt-{idx}"),
                event_at: &format!("2026-05-06T00:00:0{idx}Z"),
                input_tokens: count,
                output_tokens: 0,
                total_tokens: count,
                ..SeedEvent::default()
            })?;
        }
        let cutoff = "2026-05-08T01:00:00Z".parse()?;
        let page = Reader::default()
            .records(
                fixture.paths(),
                Request::First(Scope::default(), cutoff, Drill::default()),
                &Cancel::default(),
            )
            .expect("records page should load");
        let en = Preferences {
            english: true,
            ..Default::default()
        };
        let zh = Preferences {
            english: false,
            ..Default::default()
        };
        for row in &page.rows {
            let expected_en = match row.total_tokens {
                1 => "1 token",
                n => {
                    assert!(n == 0 || n == 2, "unexpected total_tokens: {n}");
                    if n == 0 { "0 tokens" } else { "2 tokens" }
                }
            };
            let label = row_accessibility_label(row, 1, false, &ReportTimezone::Utc, en);
            let detail = detail_token_summary(row, en);
            assert!(label.contains(&format!("· {expected_en} ·")), "{label}");
            assert!(detail.contains(&format!("· {expected_en} ·")), "{detail}");

            let count = row.total_tokens;
            let zh_label = row_accessibility_label(row, 1, false, &ReportTimezone::Utc, zh);
            let zh_detail = detail_token_summary(row, zh);
            assert!(
                zh_label.contains(&format!("· {count} Token ·")),
                "{zh_label}"
            );
            assert!(
                zh_detail.contains(&format!("· {count} Token ·")),
                "{zh_detail}"
            );
        }
        assert_eq!(page.rows.len(), 3);
        Ok(())
    }
}
