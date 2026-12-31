use std::ops::Range;

use gpui::{Context, Div, FontWeight, Role, Stateful, div, prelude::*, px, relative, rgb, text};
use llmusage::query::{
    StatisticsDistribution, StatisticsMetric as Metric, StatisticsMetrics, StatisticsRank,
    StatisticsSplit as Split,
};

use super::{Calendar, Chart, Drill, Mark, Preferences, Sky, Target, Workbench};
use crate::{
    model::records::Selection,
    readings::{cost, grouped},
    workbench::controls::Reveal,
};

// The query returns only observed combinations. Index them once, off the UI
// thread, so a missing slice is never displayed as a measured zero.
pub(super) struct Plot {
    data: StatisticsDistribution,
    chart: Chart,
    peak: f64,
    slices: Vec<Range<usize>>,
}

impl Plot {
    pub(super) fn new(data: StatisticsDistribution, chart: Chart) -> Self {
        let mut slices = vec![0..0; data.periods.len()];
        for (index, point) in data.series.iter().enumerate() {
            let range = &mut slices[point.period];
            if range.start == range.end {
                range.start = index;
            }
            range.end = index + 1;
        }
        let peak = data
            .periods
            .iter()
            .map(|period| value(chart.metric, &period.metrics))
            .fold(0., f64::max);
        Self {
            data,
            chart,
            peak,
            slices,
        }
    }

    pub(super) fn periods(&self) -> usize {
        self.data.periods.len()
    }

    pub(super) fn period_index(&self, label: &str) -> Option<usize> {
        self.data
            .periods
            .iter()
            .position(|period| period.label == label)
    }

    pub(super) fn ranks(&self) -> &[StatisticsRank] {
        match self.chart.split {
            Split::Model => &self.data.models,
            Split::Source => &self.data.sources,
        }
    }
}

fn value(metric: Metric, m: &StatisticsMetrics) -> f64 {
    match metric {
        Metric::Tokens => m.total_tokens as f64,
        Metric::Records => m.event_count as f64,
        Metric::Cost => m.cost_usd.unwrap_or_default(),
    }
}

fn reading(metric: Metric, m: &StatisticsMetrics, p: Preferences) -> String {
    match metric {
        Metric::Tokens => grouped(m.total_tokens as u64),
        Metric::Records => grouped(m.event_count as u64),
        Metric::Cost => {
            let priced = m.priced_records as u64;
            let events = m.event_count as u64;
            let amount = cost(m.cost_usd, priced, events, p.english);
            format!("{amount} · {} {priced}/{events}", p.tr("已计价", "Priced"))
        }
    }
}

pub(super) struct View<'a, 'b> {
    pub p: Preferences,
    pub sky: Sky,
    pub targets: &'a [Target],
    pub scroll: &'a gpui::ScrollHandle,
    pub reveal_target: Option<usize>,
    pub focused: Option<usize>,
    pub selection: &'a Selection,
    pub cx: &'a Context<'b, Workbench>,
}

impl View<'_, '_> {
    fn item(&self, slot: usize, name: String, mark: Mark, drill: Option<Drill>) -> Stateful<Div> {
        let sky = self.sky;
        let target = &self.targets[slot];
        let base = div()
            .id(("record-mark", slot))
            .aria_label(name)
            .min_h(self.sky.metrics.target())
            .min_w_0()
            .px(px(8.))
            .border_2()
            .border_color(gpui::transparent_black())
            .rounded(px(8.));
        let Some(drill) = drill else {
            return base.role(Role::Status);
        };
        base.role(Role::Button)
            .track_focus(&target.focus)
            .anchor_scroll(Some(target.anchor.clone()))
            .hover(move |s| {
                if sky.high_contrast {
                    s.border_color(rgb(sky.secondary))
                } else {
                    s.bg(rgb(sky.rail))
                }
            })
            .when(!sky.high_contrast, |el| {
                el.active(move |s| s.bg(rgb(sky.input_wash)).text_color(rgb(sky.input)))
            })
            .focus(move |s| sky.focus_outline(s))
            .on_click(self.cx.listener(move |this, _, window, cx| {
                if !this.records.navigating() {
                    let label = match &mark {
                        Mark::Period(label) | Mark::Name(label) | Mark::Day(label) => label,
                    };
                    this.records.explorer.panel.invoker = Some(mark.clone());
                    this.enter_drill(drill.clone(), label.clone(), window, cx);
                }
            }))
    }

    fn rank_fill(&self, rank: usize) -> gpui::Background {
        match rank {
            0 | 4 => self.sky.input_mark().fill(),
            1 | 3 => self.sky.output_mark().fill(),
            2 => rgb(self.sky.ink).into(),
            _ => rgb(self.sky.secondary).into(),
        }
    }

    pub(super) fn trend(&self, plot: &Plot, shown: Range<usize>, stack: bool) -> Div {
        let p = self.p;
        let metric = plot.chart.metric;
        let unit = match metric {
            Metric::Tokens => p.tr("Token", "Tokens"),
            Metric::Records => p.tr("记录数", "Records"),
            Metric::Cost => p.tr("估算费用", "Estimated cost"),
        };
        let (dimension, split) = match plot.chart.split {
            Split::Model => (p.tr("模型", "Model"), p.tr("按模型", "By model")),
            Split::Source => (p.tr("来源", "Source"), p.tr("按来源", "By source")),
        };
        let mut chart = div()
            .flex_1()
            .min_w_0()
            .when(stack, |el| el.flex_none().w_full())
            .bg(rgb(self.sky.sheet))
            .border_1()
            .border_color(rgb(self.sky.divider))
            .rounded(px(8.))
            .p(self.sky.metrics.gap(8.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(text!(format!("{unit} · {split}"))),
            );
        let count = shown.len();
        let mut period_focus = None;
        let mut gaps = 0;
        for (slot, index) in shown.enumerate() {
            let period = &plot.data.periods[index];
            // Compare real instants. The spring clock jump is contiguous,
            // and both occurrences of the autumn hour are real data.
            if index > 0 && plot.data.periods[index - 1].end_at < period.start_at {
                let local = |instant: chrono::DateTime<chrono::Utc>| {
                    super::super::view::local_time(
                        instant.fixed_offset(),
                        &self.selection.timezone,
                        "%F %R %:z",
                    )
                };
                let message = format!(
                    "{} · {} – {}",
                    p.tr("无记录", "No records"),
                    local(plot.data.periods[index - 1].end_at),
                    local(period.start_at)
                );
                chart = chart.child(
                    div()
                        .id(("record-gap", index))
                        .accessibility_id(format!("record-gap-{index}"))
                        .role(Role::Status)
                        .aria_label(message.clone())
                        .text_color(rgb(self.sky.secondary))
                        .px(px(8.))
                        .child(message),
                );
                gaps += 1;
            }
            if self.reveal_target == Some(slot) {
                period_focus = Some(1 + slot + gaps);
            }
            let label = if period.unit == "hour" {
                chrono::DateTime::parse_from_rfc3339(&period.label)
                    .map(|at| at.format("%Y-%m-%d %H:%M %:z").to_string())
                    .unwrap_or_else(|_| period.label.clone())
            } else {
                period.label.clone()
            };
            let total = reading(metric, &period.metrics, p);
            let mut bar = div()
                .flex()
                .w_full()
                .h(self.sky.metrics.px(12.))
                .bg(rgb(self.sky.rail))
                .overflow_hidden();
            let mut parts = div().flex().flex_wrap().gap_x(px(12.)).min_w_0();
            let current = self.focused == Some(slot);
            let mut description = if current {
                format!("{} · {total} {unit}", p.tr("当前", "Current"))
            } else {
                format!("{total} {unit}")
            };
            for point in &plot.data.series[plot.slices[index].clone()] {
                let rank = point.rank as usize;
                let fill = self.rank_fill(rank);
                let width = value(metric, &point.metrics);
                if width > 0. {
                    bar = bar.child(
                        div()
                            .w(relative((width / plot.peak) as f32))
                            .h_full()
                            .bg(fill)
                            .border_r_1()
                            .border_color(rgb(self.sky.sheet)),
                    );
                }
                let part = format!("{}: {}", rank + 1, reading(metric, &point.metrics, p));
                description.push_str(" · ");
                description.push_str(&part);
                parts = parts.child(
                    div()
                        .flex()
                        .gap(px(4.))
                        .items_center()
                        .child(div().size(px(8.)).bg(fill))
                        .child(part),
                );
            }
            let name = format!("{} · {label}", p.tr("时段", "Period"));
            let item = self
                .item(
                    slot,
                    name,
                    Mark::Period(period.label.clone()),
                    self.selection.period(period),
                )
                .accessibility_id(format!("record-period-{index}"))
                .aria_value(description)
                .py(px(4.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_between()
                        .gap_x(px(8.))
                        .child(label)
                        .when(current, |row| row.child(p.tr("当前", "Current")))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .font_family(self.sky.numbers)
                                .ml(gpui::auto())
                                .text_right()
                                .child(total),
                        ),
                )
                .child(bar)
                .child(parts);
            chart = chart.child(item);
        }
        let mut list = div()
            .min_w_0()
            .when(stack, |el| el.w_full())
            .when(!stack, |el| el.w(relative(0.39)))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(text!(format!("{dimension} · {unit}"))),
            );
        for (index, rank) in plot.ranks().iter().enumerate() {
            let label = match rank.name.as_deref() {
                None => p.tr("其他", "Other"),
                Some(name) if name.trim().is_empty() => p.tr("未命名", "Unnamed"),
                Some(name) => name,
            };
            let name = format!("{dimension} · {label}");
            let drill = rank
                .name
                .as_deref()
                .and_then(|n| self.selection.named(plot.chart.split, n));
            let amount = reading(metric, &rank.metrics, p);
            list = list.child(
                self.item(count + index, name, Mark::Name(label.to_owned()), drill)
                    .accessibility_id(format!("record-rank-{index}"))
                    .aria_value(amount.clone())
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x(px(8.))
                    .child(div().size(px(8.)).bg(self.rank_fill(index)))
                    .child((index + 1).to_string())
                    .child(
                        div()
                            .flex_1()
                            .min_w(self.sky.metrics.text(80.))
                            .truncate()
                            .child(label.to_owned()),
                    )
                    .child(
                        div()
                            .id(("rank-amount", index))
                            .accessibility_id(format!("record-rank-{index}-amount"))
                            .role(Role::Label)
                            .aria_value(amount.clone())
                            .max_w_full()
                            .ml(gpui::auto())
                            .text_right()
                            .font_family(self.sky.numbers)
                            .child(amount),
                    ),
            );
        }
        // Both groups start with a heading. Resolve actual child bounds after
        // layout so scrolling the surrounding sheet cannot displace the focus.

        let rank = self
            .reveal_target
            .and_then(|i| i.checked_sub(count))
            .map(|i| i + 1);
        div()
            .flex()
            .w_full()
            .items_start()
            .gap(px(16.))
            .when(stack, |el| el.flex_col())
            .child(Reveal::child(chart, period_focus, self.scroll))
            .child(Reveal::child(list, rank, self.scroll))
    }

    pub(super) fn calendar(&self, calendar: &Calendar, shown: Range<usize>, columns: usize) -> Div {
        let p = self.p;
        let days = &calendar.days;
        let short = days.len() <= 14;
        let mut body = div().flex().flex_col().gap(px(8.));
        if !short {
            body = body.child(text!(format!(
                "{} · {} – {}",
                p.tr("覆盖日期", "Coverage"),
                days[0].date,
                days[days.len() - 1].date
            )));
        }
        if days.len() > 28 {
            body = body.child(text!(format!(
                "{} – {}",
                days[shown.start].date,
                days[shown.end - 1].date
            )));
        }
        let mut row = div().flex().gap(px(4.));
        let count = shown.len();
        for (slot, index) in shown.enumerate() {
            let point = &days[index];
            let key = point.date.clone();
            let events = grouped(point.event_count as u64);
            let tokens = grouped(point.total_tokens as u64);
            let title = if p.english {
                format!(
                    "Date · {key} · {events} {} · {tokens} {}",
                    p.unit(point.event_count as u64, "条记录", "record", "records"),
                    p.unit(point.total_tokens as u64, "Token", "token", "tokens")
                )
            } else {
                format!("日期 · {key} · {events} 条记录 · {tokens} Token")
            };
            let mut cell = self
                .item(slot, title, Mark::Day(key.clone()), calendar.day(index))
                .accessibility_id(format!("record-day-{key}"))
                .flex_1()
                .min_w(self.sky.metrics.target())
                .px(px(0.))
                .flex()
                .flex_col()
                .justify_center()
                .items_center()
                .when(point.event_count > 0, |el| {
                    el.bg(rgb(self.sky.input_wash))
                        .text_color(rgb(self.sky.input))
                })
                .when(point.event_count == 0, |el| {
                    el.text_color(rgb(self.sky.secondary))
                })
                .child(if short && count <= 3 {
                    key
                } else {
                    key[5..].to_owned()
                });
            if point.event_count > 0 {
                cell = cell.child(div().font_weight(FontWeight::SEMIBOLD).child(events));
            } else {
                cell = cell.child("–");
            }
            row = row.child(cell);
            if (slot + 1).is_multiple_of(columns) || slot + 1 == count {
                if slot + 1 == count && !short {
                    for _ in 0..(columns - count % columns) % columns {
                        row = row.child(div().flex_1());
                    }
                }
                body = body.child(row);
                row = div().flex().gap(px(4.));
            }
        }
        body.child(div().text_color(rgb(self.sky.secondary)).child(text!(p.tr(
            "日期下方为记录数。选择有记录的日期查看明细。",
            "Counts are records. Select an active date to inspect its events."
        ))))
    }
}
