use gpui::{Context, Div, KeyDownEvent, Role, Stateful, div, prelude::*, px, relative, rgb};
use llmusage::query::{HourOfWeekCell, SessionAnalysis, SessionDay};

use super::{
    DAY, METRIC, State, WEEK, Workbench,
    view::{retry, section},
};
use crate::{prefs::Preferences, readings::grouped, theme::Sky, workbench::live_status};

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Metric {
    #[default]
    Tokens,
    Records,
    Sessions,
}

impl Metric {
    fn label(self, p: Preferences) -> &'static str {
        match self {
            Self::Tokens => p.tr("Token", "Tokens"),
            Self::Records => p.tr("记录", "Records"),
            Self::Sessions => p.tr("去重会话", "Distinct sessions"),
        }
    }

    fn value(self, day: &SessionDay) -> u64 {
        (match self {
            Self::Tokens => day.total_tokens,
            Self::Records => day.event_count,
            Self::Sessions => day.session_count,
        }) as u64
    }
}

#[derive(Clone, Copy)]
enum Plot {
    Daily,
    Weekly,
}

impl Plot {
    fn cursor(self, state: &mut State) -> &mut Option<usize> {
        match self {
            Self::Daily => &mut state.day,
            Self::Weekly => &mut state.cell,
        }
    }

    fn select(self, index: usize, view: &mut Workbench, cx: &mut Context<Workbench>) {
        let cursor = self.cursor(&mut view.sessions);
        if *cursor != Some(index) {
            *cursor = Some(index);
            cx.notify();
        }
    }

    fn control(
        self,
        state: &State,
        label: &'static str,
        value: &str,
        n: usize,
        sky: Sky,
        cx: &Context<Workbench>,
    ) -> Stateful<Div> {
        let (slot, id, stride) = match self {
            Self::Daily => (DAY, "session-days", 1),
            Self::Weekly => (WEEK, "session-hours", 24),
        };
        let target = &state.targets[slot];
        div()
            .id(id)
            .accessibility_id(id)
            .track_focus(&target.focus)
            .anchor_scroll(Some(target.anchor.clone()))
            .role(Role::Button)
            .aria_label(label)
            .aria_value(value.to_owned())
            .aria_keyshortcuts("ArrowLeft ArrowRight ArrowUp ArrowDown Home End PageUp PageDown")
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(8.))
            .bg(rgb(sky.sheet))
            .border_2()
            .border_color(gpui::transparent_black())
            .rounded(px(8.))
            .hover(move |s| s.border_color(rgb(sky.secondary)))
            .focus(move |s| sky.focus_outline(s))
            .on_key_down(cx.listener(move |view, e: &KeyDownEvent, _, cx| {
                let current = self.cursor(&mut view.sessions).unwrap_or(n - 1);
                let next = match e.keystroke.key.as_str() {
                    "left" => current.saturating_sub(1),
                    "right" => (current + 1).min(n - 1),
                    "up" => current.checked_sub(stride).unwrap_or(current),
                    "down" if current + stride < n => current + stride,
                    "down" => current,
                    "home" => 0,
                    "end" => n - 1,
                    _ => return,
                };
                cx.stop_propagation();
                self.select(next, view, cx);
            }))
            // Keep one full-size target across every bar and hour cell.
            // Pointer and keyboard activation both advance one step.
            .on_click(cx.listener(move |view, _, window, cx| {
                window.focus(&view.sessions.targets[slot].focus, cx);
                let current = self.cursor(&mut view.sessions).unwrap_or(n - 1);
                self.select((current + 1) % n, view, cx);
            }))
    }
}

impl State {
    pub(super) fn daily(
        &self,
        data: &SessionAnalysis,
        p: Preferences,
        sky: Sky,
        cx: &Context<Workbench>,
    ) -> Div {
        let mut controls = div()
            .id("daily-metrics")
            .role(Role::RadioGroup)
            .aria_label(p.tr("活动指标", "Activity metric"))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.));
        for (slot, metric) in [Metric::Tokens, Metric::Records, Metric::Sessions]
            .into_iter()
            .enumerate()
        {
            let id = ["daily-tokens", "daily-records", "daily-sessions"][slot];
            let slot = METRIC + slot;
            controls = controls.child(
                self.choice(slot, id, metric.label(p), self.metric == metric, sky)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        window.focus(&view.sessions.targets[slot].focus, cx);
                        view.sessions.metric = metric;
                        cx.notify();
                    })),
            );
        }
        let days = &data.days;
        let n = days.len();
        let index = self.day.unwrap_or(n - 1);
        let day = &days[index];
        let value = format!(
            "{} · {} · {}",
            day.day,
            self.metric.label(p),
            grouped(self.metric.value(day))
        );
        let peak = days.iter().map(|day| self.metric.value(day)).max().unwrap();
        let mut bars = div()
            .flex()
            .items_end()
            .h(sky.metrics.px(92.))
            .border_b_1()
            .border_color(rgb(sky.secondary));
        for (i, day) in days.iter().enumerate() {
            let count = self.metric.value(day);
            let style = sky.day_bar(i == index);
            bars = bars.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .relative()
                    .flex()
                    .items_end()
                    .justify_center()
                    // Reserve a separate marker lane even above the tallest bar.
                    .pt(px(8.))
                    .when_some(style.marker, |el, marker| {
                        el.bg(rgb(style.background)).child(
                            div()
                                .absolute()
                                .top_0()
                                .w_full()
                                .max_w(px(16.))
                                .h(px(4.))
                                .bg(rgb(marker)),
                        )
                    })
                    .child(
                        div()
                            .w(relative(0.8))
                            .max_w(px(80.))
                            .min_h(px(2.))
                            .h(relative(count as f32 / peak.max(1) as f32))
                            .bg(rgb(style.fill)),
                    ),
            );
        }
        let heading = p.tr("日期与读数", "Date and value");
        let hint = if p.english {
            format!(
                "Last {n} active {} · Click for next date or use arrows",
                p.unit(n as u64, "个活跃日期", "date", "dates")
            )
        } else {
            format!("最近 {n} 个活跃日期 · 点击看下一日，方向键切换")
        };
        let plot = Plot::Daily
            .control(self, heading, &value, n, sky, cx)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_between()
                    .gap(px(8.))
                    .child(live_status("day-readout", value))
                    .child(div().text_color(rgb(sky.secondary)).child(format!(
                        "{} {}",
                        p.tr("峰值", "Peak"),
                        grouped(peak)
                    ))),
            )
            .child(bars)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_color(rgb(sky.secondary))
                    .child(days[0].day.clone())
                    .when(n > 1, |el| el.child(days[n - 1].day.clone())),
            );
        section()
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .justify_between()
                    .gap(px(8.))
                    .child(controls),
            )
            .child(div().text_color(rgb(sky.secondary)).child(hint))
            .child(plot)
    }

    pub(super) fn weekly(&self, p: Preferences, sky: Sky, cx: &Context<Workbench>) -> Div {
        let panel = section();
        match &self.week.result {
            None => panel.child(live_status(
                "week-loading",
                p.tr("正在读取每周活动…", "Loading weekly activity…"),
            )),
            Some(Err(error)) => panel.child(
                retry(
                    "retry-week",
                    *error,
                    p.tr("重试每周活动", "Retry weekly activity"),
                    p,
                    sky,
                    57,
                )
                .track_focus(&self.targets[WEEK].focus)
                .anchor_scroll(Some(self.targets[WEEK].anchor.clone()))
                .on_click(cx.listener(|view, _, _, cx| view.load_week(cx))),
            ),
            Some(Ok(cells)) if cells.iter().all(|c| c.event_count == 0) => {
                panel.child(live_status(
                    "week-empty",
                    p.tr("没有每周活动记录。", "No weekly activity."),
                ))
            }
            Some(Ok(cells)) => panel.child(self.grid(cells, p, sky, cx)),
        }
    }

    fn grid(
        &self,
        cells: &[HourOfWeekCell],
        p: Preferences,
        sky: Sky,
        cx: &Context<Workbench>,
    ) -> Stateful<Div> {
        let days = if p.english {
            ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
        } else {
            ["周一", "周二", "周三", "周四", "周五", "周六", "周日"]
        };
        let index = self.cell.unwrap_or(cells.len() - 1);
        let current = &cells[index];
        let value = format!(
            "{} {:02}:00 · {} {} · {} {}",
            days[current.dow as usize],
            current.hour,
            grouped(current.total_tokens as u64),
            p.unit(current.total_tokens as u64, "Token", "token", "tokens"),
            grouped(current.event_count as u64),
            p.unit(current.event_count as u64, "条记录", "record", "records")
        );
        let peak = cells.iter().map(|c| c.total_tokens).max().unwrap().max(1) as f32;
        let mut grid = Plot::Weekly
            .control(
                self,
                p.tr("星期与小时", "Day and hour"),
                &value,
                cells.len(),
                sky,
                cx,
            )
            .child(live_status("week-readout", value))
            .child(div().text_color(rgb(sky.secondary)).child(p.tr(
                "柱高表示 Token · 点击看下一小时，方向键切换",
                "Height in tokens · Click for next hour or use arrows",
            )))
            .child(
                div()
                    .flex()
                    .pl(sky.metrics.text(40.))
                    .children(["00", "06", "12", "18"].map(|hour| div().flex_1().child(hour))),
            );
        for (d, row) in cells.as_chunks::<24>().0.iter().enumerate() {
            let mut line = div()
                .flex()
                .h(sky.metrics.text(24.))
                .child(div().w(sky.metrics.text(40.)).child(days[d]));
            for (h, cell) in row.iter().enumerate() {
                let i = d * 24 + h;
                line = line.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .items_end()
                        .justify_center()
                        .bg(rgb(sky.rail))
                        .border_2()
                        .border_color(if i == index {
                            rgb(sky.focus)
                        } else {
                            rgb(sky.sheet)
                        })
                        .when(cell.event_count > 0, |el| {
                            el.child(
                                div()
                                    .w_full()
                                    .min_h(px(2.))
                                    .h(relative(cell.total_tokens as f32 / peak))
                                    .bg(rgb(sky.ink)),
                            )
                        }),
                );
            }
            grid = grid.child(line);
        }
        grid
    }
}
