use gpui::{FontWeight, relative};
use llmusage::query::{
    ExplorerCount, ExplorerCoverage, ExplorerDimension as Group, ExplorerGranularity as Period,
    ExplorerMetric as Metric, ExplorerReport, ExplorerTokenType as Token,
};

use super::{controls::Choice, *};
use crate::{
    model::usage::Peak,
    readings::{cost, grouped},
    workbench::controls::Reveal,
};

const PAGE_SIZE: usize = 8;

fn number(
    value: f64,
    exact: Option<&ExplorerCount>,
    price: Option<ExplorerCoverage>,
    p: Preferences,
) -> String {
    if let Some(exact) = exact {
        return match exact.whole() {
            Some(whole) => grouped(whole) + &exact.suffix(),
            None => exact.to_string(),
        };
    }
    if let Some(price) = price {
        return cost(
            Some(value),
            price.priced as u64,
            price.samples as u64,
            p.english,
        );
    }
    if value.fract() == 0. {
        grouped(value as u64)
    } else {
        // Attribution can split a single token between sibling calls.
        value.to_string()
    }
}

fn reason(report: &ExplorerReport, token_filter: bool, p: Preferences) -> Option<String> {
    let payload = &report.payload;
    let support = &payload.support;
    let message = support.reason.as_deref().or(payload.warning.as_deref())?;
    if p.english {
        let state = match support.level.as_str() {
            "degraded" if support.supported => "Partial data",
            "degraded" => "Missing observations",
            "no_data" => "No data",
            "unsupported" => "Unsupported",
            _ => return Some(message.into()),
        };
        return Some(format!("{state} · {message}"));
    }
    match support.level.as_str() {
        "unsupported" if token_filter => Some("按 Token 类型筛选仅支持“Token 总量”指标。".into()),
        "unsupported" => Some("按 Token 类型分组仅支持“Token 总量”指标。".into()),
        "no_data" => Some("没有符合这些条件的用量记录。".into()),
        "degraded" => {
            let names = report.omitted_sources.join(", ");
            let fact = if support.strategy == "turn" {
                "轮次"
            } else {
                "工具归因"
            };
            Some(if support.supported {
                format!("部分数据 · 已排除缺少{fact}明细的来源：{names}。")
            } else {
                format!("无法分析 · 以下来源缺少{fact}明细：{names}。")
            })
        }
        _ => Some(message.into()),
    }
}

// GPUI cannot break all unspaced identifiers at their column boundary. Keep
// the original in the accessible name and fold only the visual text.
fn folded(label: &str) -> String {
    let mut result = String::with_capacity(label.len());
    let mut width = 0;
    for c in label.chars() {
        let units = if c.is_ascii() { 1 } else { 2 };
        if width + units > 28 {
            result.push('\n');
            width = 0;
        }
        result.push(c);
        width += units;
    }
    result
}

fn group_name(group: Group, label: &str, key: &str, other: bool, p: Preferences) -> String {
    if other {
        return p.tr("其他", "Other").into();
    }
    if group == Group::TokenType
        && let Some(token) = Token::parse(key)
    {
        return Choice::Token(Some(token)).label(p).into();
    }
    match (group, key) {
        (Group::Tool | Group::ToolKind, "(non-tool)") | (Group::IsTool, "non_tool") => {
            p.tr("非工具", "Non-tool").into()
        }
        (Group::IsTool, "tool") => p.tr("工具", "Tool").into(),
        _ if label.is_empty() => key.into(),
        _ if key != label && !key.is_empty() => format!("{label} · {key}"),
        _ => label.into(),
    }
}

struct Plot<'a> {
    report: &'a ExplorerReport,
    series: bool,
    peak: &'a Peak,
    counts: Option<&'a [ExplorerCount]>,
    sky: Sky,
    prefs: Preferences,
}

impl Plot<'_> {
    fn row(
        &self,
        index: usize,
        focus: &FocusHandle,
        selected: bool,
        cx: &Context<Workbench>,
    ) -> impl IntoElement + use<> {
        let p = self.prefs;
        let sky = self.sky;
        let data = &self.report.payload;
        let (name, value, key, price, tag) = if self.series {
            let point = &data.series[index];
            (
                group_name(data.group_by, &point.label, &point.key, point.is_other, p),
                point.value,
                &point.key,
                self.report.pricing.as_ref().map(|v| v.series[index]),
                point.bucket.clone(),
            )
        } else {
            let row = &data.rows[index];
            let tag = if data.metric != Metric::Sessions
                && !(data.metric == Metric::Turns && data.support.strategy == "attribution")
                && data.totals.value > 0.
                && self
                    .report
                    .pricing
                    .as_ref()
                    .is_none_or(|v| v.rows[index].priced > 0)
            {
                format!("{} · {:.2}%", index + 1, row.share * 100.)
            } else {
                (index + 1).to_string()
            };
            (
                group_name(data.group_by, &row.label, &row.key, row.is_other, p),
                row.value,
                &row.key,
                self.report.pricing.as_ref().map(|v| v.rows[index]),
                tag,
            )
        };
        let (fill, wash) = match (data.group_by, key.as_str()) {
            (Group::TokenType, "input") => (sky.input_mark().fill(), sky.input_wash),
            (Group::TokenType, "output") => (sky.output_mark().fill(), sky.output_wash),
            _ => (rgb(sky.ink).into(), sky.rail),
        };
        let display = number(value, self.counts.map(|values| &values[index]), price, p);
        let metric = Choice::Metric(data.metric).label(p);
        let slot = usize::from(!self.series);
        let details = if let Some(coverage) = price {
            let mut text = format!(
                "{metric} · {} {}/{}",
                p.tr("已计价", "Priced"),
                coverage.priced,
                coverage.samples
            );
            if coverage.priced > 0 {
                text.push_str(&format!(" · ${value}"));
            }
            text
        } else {
            metric.to_string()
        };
        let id = if self.series {
            "usage-point"
        } else {
            "usage-rank"
        };
        let target = focus.clone();
        div()
            .id((id, index))
            .track_focus(focus)
            .role(Role::ListBoxOption)
            .accessibility_id(format!("{id}-{index}"))
            .aria_selected(selected)
            .aria_label(format!("{tag} · {name} · {display} · {metric}"))
            .min_h(sky.metrics.target())
            .cursor_pointer()
            .when(selected, |el| el.bg(rgb(sky.rail)))
            .hover(move |s| s.border_color(rgb(sky.secondary)))
            .active(move |s| s.border_color(rgb(sky.focus)))
            .on_click(cx.listener(move |view, _, window, cx| {
                window.focus(&target, cx);
                if view.usage.selected != Some((slot, index)) {
                    view.usage.selected = Some((slot, index));
                    // Space expands the focused row. Reveal its new bounds once,
                    // then leave wheel and keyboard scrolling free.
                    view.reveal = Reveal::default();
                    cx.notify();
                }
            }))
            .border_2()
            .border_color(gpui::transparent_black())
            .focus(move |s| sky.focus_outline(s))
            .flex()
            .flex_col()
            .gap(px(4.))
            .p(px(4.))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(sky.metrics.gap(8.))
                    .justify_between()
                    .child(div().text_color(rgb(sky.secondary)).child(text!(tag)))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(180.))
                            .text_right()
                            .font_family(sky.numbers)
                            .child(text!(display)),
                    ),
            )
            .child(div().child(text!(folded(&name))))
            .when(selected, |row| {
                row.child(
                    div()
                        .text_color(rgb(sky.ink))
                        .child(text!(format!("{} · {details}", p.tr("已选", "Selected")))),
                )
            })
            .child(
                div()
                    .w_full()
                    .h(sky.metrics.px(4.))
                    .bg(rgb(if sky.high_contrast { sky.sheet } else { wash }))
                    .when(value > 0., |bar| {
                        bar.child(
                            div()
                                .h_full()
                                .w(relative((value / self.peak.value) as f32))
                                .bg(fill),
                        )
                    }),
            )
    }

    fn render(&self, view: &Workbench, cx: &Context<Workbench>) -> Div {
        let p = self.prefs;
        let data = &self.report.payload;
        let sky = self.sky;
        let slot = usize::from(!self.series);
        let count = if self.series {
            data.series.len()
        } else {
            data.rows.len()
        };
        let pages = count.div_ceil(PAGE_SIZE);
        let page = view.usage.pages[slot].min(pages.saturating_sub(1));
        let start = page * PAGE_SIZE;
        let base = 140 + slot as isize * 20;
        // Two page controls precede the reusable row handles in each plot.
        let row_focus = move |view: &Workbench, i: usize, cx: &gpui::App| {
            view.actions.focus(
                ("usage-row", slot * PAGE_SIZE + i),
                base + 2 + i as isize,
                cx,
            )
        };
        let section = if self.series {
            p.tr("时间序列", "Time series")
        } else {
            p.tr("排行", "Ranking")
        };
        let title = format!(
            "{section} · {}",
            if self.series {
                Choice::Period(data.granularity)
            } else {
                Choice::Group(data.group_by)
            }
            .label(p)
        );
        let mut plot = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(sky.metrics.gap(8.))
            .child(
                div()
                    .text_size(crate::theme::type_size(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(text!(title)),
            )
            .child(
                div()
                    .text_color(rgb(sky.secondary))
                    .child(text!(Choice::Metric(data.metric).label(p))),
            );
        if count == 0 {
            return plot.child(text!(if data.granularity == Period::Total {
                p.tr(
                    "总计不含序列。选择按日、周或月查看趋势。",
                    "Total has no series. Choose daily, weekly or monthly.",
                )
            } else {
                p.tr("此范围没有序列点。", "No points in this range.")
            }));
        }
        if self.peak.value > 0. {
            let peak = if self.report.pricing.is_some() {
                format!("${}", self.peak.value)
            } else {
                number(self.peak.value, self.peak.count.as_ref(), None, p)
            };
            let scale = format!("{} · 0 → {peak}", p.tr("刻度", "Scale"));
            let id = if self.series {
                "usage-scale-series"
            } else {
                "usage-scale-rank"
            };
            plot = plot.child(
                div()
                    .id(id)
                    .accessibility_id(id)
                    .role(Role::Label)
                    .aria_label(scale.clone())
                    .text_color(rgb(sky.secondary))
                    .child(text!(scale)),
            );
        }
        if pages > 1 {
            let button = |forward: bool| {
                let label = if forward {
                    p.tr("下一页", "Next")
                } else {
                    p.tr("上一页", "Previous")
                };
                let enabled = if forward { page + 1 < pages } else { page > 0 };
                let id = slot * 2 + usize::from(forward);
                if !enabled {
                    return div()
                        .min_h(sky.metrics.target())
                        .flex()
                        .items_center()
                        .text_color(rgb(sky.secondary))
                        .when(sky.high_contrast, |el| el.line_through())
                        .child(text!(label))
                        .into_any_element();
                }
                view.actions
                    .button(
                        cx,
                        ("usage-page", id),
                        label,
                        base + isize::from(forward),
                        false,
                        sky,
                    )
                    .accessibility_id(format!("usage-page-{id}"))
                    .aria_label(format!("{section} · {label}"))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.usage.pages[slot] = if forward { page + 1 } else { page - 1 };
                        view.usage.selected = None;
                        // Pages reuse the first tab stop, even for a taller row.
                        view.reveal = Reveal::default();
                        window.focus(&row_focus(view, 0, cx), cx);
                        cx.notify();
                    }))
                    .into_any_element()
            };
            let pager_focus = (0..2).any(|i| {
                view.reveal.targets(&view.actions.focus(
                    ("usage-page", slot * 2 + i),
                    base + i as isize,
                    cx,
                ))
            });
            plot = plot.child(Reveal::child(
                div().child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(sky.metrics.gap(8.))
                        .items_center()
                        .child(button(false))
                        .child(text!(format!("{} / {pages}", page + 1)))
                        .child(button(true)),
                ),
                pager_focus.then_some(0),
                &view.usage.scroll,
            ));
        }
        let mut rows = div().flex().flex_col().gap(sky.metrics.gap(8.));
        let mut focused = None;
        for (i, index) in (start..(start + PAGE_SIZE).min(count)).enumerate() {
            let focus = row_focus(view, i, cx);
            if view.reveal.targets(&focus) {
                focused = Some(i);
            }
            rows = rows.child(self.row(
                index,
                &focus,
                view.usage.selected == Some((slot, index)),
                cx,
            ));
        }
        plot.child(
            Reveal::child(rows, focused, &view.usage.scroll)
                .id(("usage-plot", slot))
                .accessibility_id(format!("usage-plot-{slot}"))
                .role(Role::ListBox)
                .aria_label(format!(
                    "{section} · {}",
                    Choice::Metric(data.metric).label(p)
                )),
        )
    }
}

impl Workbench {
    pub(super) fn usage_results(
        &self,
        usage: &Usage,
        sky: Sky,
        narrow: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.prefs;
        let report = &usage.report;
        let data = &report.payload;
        let mut body = div().flex().flex_col().gap(sky.metrics.gap(12.));
        if self.scope.timezone == "local" {
            body = body.child(
                div()
                    .text_color(rgb(sky.secondary))
                    .child(text!(usage.timezone.clone())),
            );
        }
        if let Some(message) = reason(report, self.usage.query.filters.token_type.is_some(), p) {
            body = body.child(status(message));
        }
        if !data.support.supported {
            if data.support.level == "unsupported" {
                body = body.child(
                    div().flex().child(
                        self.actions
                            .button(
                                cx,
                                "usage-use-tokens",
                                p.tr("改用 Token 总量", "Use total tokens"),
                                130,
                                false,
                                sky,
                            )
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.close_usage_picker(window, cx);
                                view.usage.query.metric = Metric::TotalTokens;
                                window.focus(&view.usage.triggers[0], cx);
                                view.rerun_usage(cx);
                            })),
                    ),
                );
            }
            return body;
        }
        if report.samples == 0 || data.rows.is_empty() {
            return body.child(status(p.tr(
                "没有匹配的分析数据。请检查会话、工具或范围条件。",
                "No matching observations. Check the session, tool or range.",
            )));
        }
        let total = number(
            data.totals.value,
            usage.counts.as_ref().map(|values| &values.total),
            report.pricing.as_ref().map(|v| v.total),
            p,
        );
        let samples = match data.support.strategy.as_str() {
            "attribution" => p.tr("归因份额", "Attribution shares"),
            "turn" => p.tr("轮次", "Turns"),
            _ => p.tr("记录", "Records"),
        };
        let coverage = if let Some(pricing) = &report.pricing {
            format!(
                "{samples} · {} {} / {}",
                p.tr("已计价", "Priced"),
                grouped(pricing.total.priced as u64),
                grouped(report.samples as u64)
            )
        } else {
            format!("{samples} · {}", grouped(report.samples as u64))
        };
        body =
            body.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(sky.metrics.gap(16.))
                    .items_center()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(text!(format!(
                                "{} · {}",
                                p.tr("总计", "Total"),
                                Choice::Metric(data.metric).label(p)
                            )))
                            .child(
                                div()
                                    .text_size(crate::theme::type_size(
                                        if total.chars().count() > 18 { 24. } else { 36. },
                                    ))
                                    .line_height(crate::theme::type_size(44.))
                                    .id("usage-total")
                                    .accessibility_id("usage-total")
                                    .role(Role::Group)
                                    .aria_label(total.clone())
                                    .font_family(sky.numbers)
                                    .child(text!(total)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(text!(coverage))
                            .when(report.samples < 3, |col| {
                                col.child(text!(
                                    p.tr("样本较少 · 不足 3 项", "Small sample · fewer than 3")
                                ))
                            }),
                    ),
            );
        if let Some(pricing) = &report.pricing
            && pricing.total.priced > 0
            && pricing.total.priced < report.samples
        {
            body = body.child(text!(p.tr(
                "仅已计价的金额参与汇总和占比计算。",
                "Totals and shares include only known prices."
            )));
        }
        if data.support.strategy == "attribution" {
            body = body.child(text!(p.tr("费用和 Token 在同一记录的工具调用间均分，再按工具筛选。没有工具调用的记录全部归入非工具项。", "Cost and tokens are split equally among sibling calls before filtering. Events without calls count as non-tool.")));
        }
        if data.group_by == Group::TokenType && self.usage.query.filters.token_type.is_none() {
            body = body.child(text!(p.tr("此分组显示全部 Token 类型，推理输出单列，分项之和可能与记录总量不同。", "This grouping shows all token types. Reasoning is shown separately, so the component sum may differ from recorded totals.")));
        }
        if data.metric == Metric::Turns && data.support.strategy == "attribution" {
            body = body.child(text!(p.tr(
                "同一轮次可使用多种工具，各组和时段的轮次不能相加。",
                "One turn can use several tools. Counts can overlap across groups and periods."
            )));
        }
        if data.metric == Metric::Sessions {
            body = body.child(text!(p.tr(
                "全局、各组和每个时段分别去重。同一会话可跨组或时段，不能相加。",
                "Sessions are distinct in each group, period and overall. Counts can overlap."
            )));
        }
        let plot = |series, peak| {
            Plot {
                report,
                series,
                counts: usage.counts.as_ref().map(|v| {
                    if series {
                        v.series.as_slice()
                    } else {
                        v.rows.as_slice()
                    }
                }),
                peak,
                sky,
                prefs: p,
            }
            .render(self, cx)
        };
        body.child(
            div()
                .flex()
                .gap(sky.metrics.gap(24.))
                .when(narrow, |row| row.flex_col())
                .child(plot(true, &usage.series_peak))
                .child(plot(false, &usage.rank_peak)),
        )
    }
}
