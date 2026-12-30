use std::sync::Arc;

use gpui::{
    AccessibleAction, Context, Div, FocusHandle, Pixels, Point, ScrollAnchor, ScrollHandle,
    Stateful, Subscription, Window, div, prelude::*, px, text,
};
use llmusage::query::{StatisticsMetric as Metric, StatisticsSplit as Split};

use super::{Cancel, Drill, Flight, LoadError, Page, State, Workbench};
use crate::{
    model::records::{Calendar, Chart, Selection},
    prefs::Preferences,
    theme::Sky,
    workbench::{controls::Unavailable, filters::action},
};

#[path = "plot.rs"]
mod plot;
use plot::Plot;

#[derive(Clone, Copy, Default, PartialEq)]
enum Mode {
    #[default]
    Events,
    Trend,
    Calendar,
}

#[derive(Default)]
pub(super) struct Panel {
    pub(super) drill: Drill,
    mode: Mode,
    chart: Chart,
    block: usize,
    offset: Point<Pixels>,
    invoker: Option<Mark>,
}

#[derive(Clone)]
enum Mark {
    Period(String),
    Name(String),
    Day(String),
}

enum Data {
    Trend(Plot),
    Calendar(Calendar),
}

#[derive(Default)]
pub(super) struct Explorer {
    actions: crate::workbench::controls::CommandStops,
    pub(super) panel: Panel,
    loading: Option<Flight>,
    data: Option<Result<Data, LoadError>>,
    scroll: ScrollHandle,
    controls: Vec<FocusHandle>,
    targets: Vec<Target>,
    reveal_target: Option<usize>,
}

struct Target {
    focus: FocusHandle,
    anchor: ScrollAnchor,
    _reveal: Subscription,
}

// 裁剪后的控件中心可能落在页头的其他按钮上。即使忙时也接管 UIA
// Click，阻止 GPUI 按中心坐标模拟鼠标；Focus 仍由原有焦点句柄处理。
fn bind_action(
    control: Stateful<Div>,
    busy: bool,
    cx: &Context<Workbench>,
    action: impl Fn(&mut Workbench, &mut Window, &mut Context<Workbench>) + Copy + 'static,
) -> Stateful<Div> {
    let view = cx.weak_entity();
    control
        .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
            if !busy {
                let _ = view.update(cx, |view, cx| action(view, window, cx));
            }
        })
        .when(!busy, |control| {
            control.on_click(cx.listener(move |view, _, window, cx| action(view, window, cx)))
        })
}

impl Workbench {
    pub(super) fn load_explorer(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.records;
        let explorer = &mut state.explorer;
        explorer.clear_data();
        let Some(page) = state.page.as_ref().filter(|p| !p.rows.is_empty()) else {
            return;
        };
        let mode = explorer.panel.mode;
        if mode == Mode::Events {
            return;
        }
        let chart = explorer.panel.chart;
        let selection = page.position.selection.clone();
        let reader = self.reader.clone();
        let paths = self.paths.clone();
        let token = Arc::new(Cancel::default());
        let cancel = token.clone();
        explorer.loading = Some(Flight(token.clone()));
        let read = cx.background_spawn(async move {
            if mode == Mode::Calendar {
                reader
                    .record_calendar(&paths, selection, &cancel)
                    .map(Data::Calendar)
            } else {
                reader
                    .record_chart(&paths, selection, chart, &cancel)
                    .map(|result| Data::Trend(Plot::new(result, chart)))
            }
        });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |view, cx| {
                let state = &mut view.records;
                let explorer = &mut state.explorer;
                if view.page != Page::Records
                    || !explorer.loading.as_ref().is_some_and(|f| f.matches(&token))
                {
                    return;
                }
                explorer.loading = None;
                if matches!(result, Err(LoadError::Changed)) {
                    state.invalidate();
                } else {
                    explorer.data = Some(result);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn record_control(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.records.navigating() {
            return;
        }
        let explorer = &mut self.records.explorer;
        window.focus(&explorer.controls[index], cx);
        let panel = &mut explorer.panel;
        let changed = match index {
            0..=2 => {
                let mode = [Mode::Events, Mode::Trend, Mode::Calendar][index];
                if mode == panel.mode {
                    return;
                }
                self.records.detail = None;
                panel.mode = mode;
                panel.block = 0;
                true
            }
            3..=5 => {
                let metric = [Metric::Tokens, Metric::Records, Metric::Cost][index - 3];
                let changed =
                    std::mem::discriminant(&metric) != std::mem::discriminant(&panel.chart.metric);
                panel.chart.metric = metric;
                changed
            }
            _ => {
                let split = if index == 6 {
                    Split::Model
                } else {
                    Split::Source
                };
                let changed =
                    std::mem::discriminant(&split) != std::mem::discriminant(&panel.chart.split);
                panel.chart.split = split;
                changed
            }
        };
        if changed {
            panel.invoker = None;
            explorer.scroll.set_offset(Default::default());
            self.load_explorer(cx);
            cx.notify();
        }
    }
}

impl State {
    pub(super) fn breadcrumbs(&self, p: Preferences, sky: Sky, cx: &Context<Workbench>) -> Div {
        let mut trail = div()
            .id("record-trail")
            .flex()
            .flex_1()
            .min_w_0()
            .overflow_x_scroll()
            .whitespace_nowrap()
            .gap(px(8.));
        for (index, entry) in self.trail.iter().enumerate() {
            if index > 0 {
                trail = trail.child("›");
            }
            trail = trail.child(text!(id = ("record-crumb", index), entry.label.clone()));
        }
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(bind_action(
                action(
                    "undo-drill",
                    p.tr("撤销钻取", "Undo drill-down"),
                    40,
                    false,
                    sky,
                )
                .track_focus(&self.explorer.controls[8]),
                false,
                cx,
                Workbench::undo_drill,
            ))
            .child(p.tr("临时范围", "Drill-down"))
            .child(trail)
    }
}

impl Explorer {
    pub(super) fn clear_data(&mut self) {
        self.loading = None;
        self.data = None;
    }

    pub(super) fn enter(
        &mut self,
        drill: Drill,
        window: &mut Window,
        cx: &mut Context<Workbench>,
    ) -> Panel {
        self.clear_data();
        self.panel.offset = self.scroll.offset();
        window.focus(&self.controls[8], cx);
        let chart = self.panel.chart;
        std::mem::replace(
            &mut self.panel,
            Panel {
                drill,
                chart,
                ..Panel::default()
            },
        )
    }

    pub(super) fn restore(
        &mut self,
        panel: Panel,
        window: &mut Window,
        cx: &mut Context<Workbench>,
    ) {
        self.clear_data();
        window.focus(&self.controls[panel.mode as usize], cx);
        self.panel = panel;
    }

    pub(super) fn reveal_tab(&self, reveal: &crate::workbench::controls::Reveal) -> bool {
        self.controls.iter().take(3).any(|tab| reveal.targets(tab))
    }

    pub(super) fn reveal_chart(&mut self, reveal: &crate::workbench::controls::Reveal) -> bool {
        self.reveal_target = self
            .targets
            .iter()
            .position(|target| reveal.targets(&target.focus));
        self.reveal_target.is_some()
            || self
                .controls
                .iter()
                .skip(3)
                .take(5)
                .any(|control| reveal.targets(control))
    }

    pub(super) fn show_rows(&self) -> bool {
        self.panel.mode == Mode::Events
    }

    fn ensure_controls(&mut self, cx: &Context<Workbench>) {
        if self.controls.is_empty() {
            self.controls = (0..9)
                .map(|i| {
                    let order = if i == 8 { 40 } else { 41 + i };
                    cx.focus_handle().tab_index(order).tab_stop(true)
                })
                .collect();
        }
    }

    pub(super) fn focus_mode(&mut self, window: &mut Window, cx: &mut Context<Workbench>) {
        self.ensure_controls(cx);
        window.focus(&self.controls[self.panel.mode as usize], cx);
    }

    pub(super) fn result_focused(&self, window: &Window) -> bool {
        // The drill breadcrumb (index 8) survives both empty and failed reads.
        self.controls.iter().take(8).any(|f| f.is_focused(window))
            || self.targets.iter().any(|t| t.focus.is_focused(window))
    }

    pub(super) fn controls(
        &mut self,
        busy: bool,
        p: Preferences,
        sky: Sky,
        cx: &mut Context<Workbench>,
    ) -> Div {
        self.ensure_controls(cx);
        div().flex().flex_wrap().child(
            div()
                .id("records-tabs")
                .role(gpui::Role::TabList)
                .aria_label(p.tr("记录视图", "Records view"))
                .flex()
                .flex_wrap()
                .gap(px(4.))
                .children(
                    [
                        p.tr("事件明细", "Events"),
                        p.tr("趋势与排行", "Trend and ranks"),
                        p.tr("活动日历", "Calendar"),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(index, name)| {
                        let id = ["events-tab", "trend-tab", "calendar-tab"][index];
                        let tab = sky
                            .selection(
                                id,
                                name,
                                gpui::Role::Tab,
                                self.panel.mode as usize == index,
                                busy,
                            )
                            .track_focus(&self.controls[index].clone().tab_stop(!busy));
                        let tab = bind_action(tab, busy, cx, move |this, window, cx| {
                            this.record_control(index, window, cx)
                        });
                        if busy {
                            Unavailable(tab, true).into_any_element()
                        } else {
                            tab.into_any_element()
                        }
                    }),
                ),
        )
    }

    fn control(
        &self,
        index: usize,
        name: &'static str,
        active: bool,
        sky: Sky,
        cx: &Context<Workbench>,
    ) -> Stateful<Div> {
        let id = ["metric-3", "metric-4", "metric-5", "metric-6", "metric-7"][index - 3];
        let radio = sky
            .selection(id, name, gpui::Role::RadioButton, active, false)
            .track_focus(&self.controls[index])
            .max_w_full();
        bind_action(radio, false, cx, move |this, window, cx| {
            this.record_control(index, window, cx)
        })
    }

    fn chart_controls(&self, p: Preferences, sky: Sky, cx: &Context<Workbench>) -> Div {
        let metric = match self.panel.chart.metric {
            Metric::Tokens => 3,
            Metric::Records => 4,
            Metric::Cost => 5,
        };
        let split = match self.panel.chart.split {
            Split::Model => 6,
            Split::Source => 7,
        };
        let mut controls = div().flex().flex_wrap().flex_shrink_0().gap(px(8.));
        for (start, names) in [
            (
                3,
                &[
                    p.tr("Token", "Tokens"),
                    p.tr("记录数", "Records"),
                    p.tr("估算费用", "Estimated cost"),
                ][..],
            ),
            (
                6,
                &[p.tr("按模型", "By model"), p.tr("按来源", "By source")][..],
            ),
        ] {
            let (id, label) = if start == 3 {
                ("record-metric", p.tr("趋势指标", "Trend metric"))
            } else {
                ("record-split", p.tr("排行维度", "Rank by"))
            };
            let mut group = div()
                .id(id)
                .accessibility_id(id)
                .role(gpui::Role::RadioGroup)
                .aria_label(label)
                .flex()
                .flex_wrap()
                .max_w_full()
                .gap(px(4.))
                .rounded(px(8.))
                .p(px(4.))
                .bg(gpui::rgb(sky.rail));
            for (n, label) in names.iter().enumerate() {
                let index = start + n;
                group = group.child(self.control(
                    index,
                    label,
                    index == metric || index == split,
                    sky,
                    cx,
                ));
            }
            controls = controls.child(group);
        }
        controls
    }

    pub(super) fn render(
        &mut self,
        selection: &Selection,
        p: Preferences,
        sky: Sky,
        width: Pixels,
        window: &mut Window,
        cx: &mut Context<Workbench>,
    ) -> Div {
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .flex_1()
            .min_h_0()
            .min_w_0();
        if self.panel.mode == Mode::Trend {
            panel = panel.child(self.chart_controls(p, sky, cx));
        }
        let data = match &self.data {
            None => return panel.child(text!(p.tr("正在读取分布…", "Loading distribution…"))),
            Some(Err(error)) => {
                let retry = self.actions.button(
                    cx,
                    "retry-explorer",
                    p.tr("重试分布", "Retry distribution"),
                    50,
                    false,
                    sky,
                );
                return panel.child(text!(error.message(p))).child(bind_action(
                    retry,
                    false,
                    cx,
                    |this, _, cx| {
                        this.load_explorer(cx);
                        cx.notify();
                    },
                ));
            }
            Some(Ok(data)) => data,
        };
        let (len, size) = match data {
            Data::Calendar(calendar) => (calendar.days.len(), 28),
            Data::Trend(chart) => (chart.periods(), 8),
        };
        if len == 0 {
            return panel.child(text!(p.tr("当前范围没有活动。", "No activity in range.")));
        }
        let pages = len.div_ceil(size);
        // A refresh can change both the rank order and the calendar origin.
        // Never focus a different item merely because it inherited the same slot.
        let invoker = self
            .panel
            .invoker
            .take()
            .and_then(|mark| match (data, mark) {
                (Data::Calendar(calendar), Mark::Day(date)) => {
                    let i = calendar
                        .days
                        .iter()
                        .position(|d| d.date == date && d.event_count > 0)?;
                    self.panel.block = (len - 1 - i) / size;
                    Some(i - len.saturating_sub((self.panel.block + 1) * size))
                }
                (Data::Trend(chart), Mark::Period(label)) => {
                    let i = chart.period_index(&label)?;
                    self.panel.block = i / size;
                    Some(i % size)
                }
                (Data::Trend(chart), Mark::Name(name)) => {
                    let i = chart
                        .ranks()
                        .iter()
                        .position(|r| r.name.as_ref() == Some(&name))?;
                    Some(i + (len - self.panel.block.min(pages - 1) * size).min(size))
                }
                _ => None,
            });
        self.panel.block = self.panel.block.min(pages - 1);
        let block = self.panel.block;
        let shown = match data {
            Data::Calendar(_) => {
                // Fill the most recent block first: 365 % 28 is one day.
                let end = len - block * size;
                end.saturating_sub(size)..end
            }
            Data::Trend(_) => block * size..((block + 1) * size).min(len),
        };
        if pages > 1 {
            let mut bar = div().flex().items_center().flex_shrink_0().gap(px(8.));
            let calendar = matches!(data, Data::Calendar(_));
            for (id, older, name) in [
                (0_usize, true, p.tr("较早", "Earlier")),
                (1, false, p.tr("较晚", "Later")),
            ] {
                let dest = if older == calendar {
                    block + 1
                } else {
                    block.wrapping_sub(1)
                };
                if dest < pages {
                    let button = self.actions.button(
                        cx,
                        ("period-block", id),
                        name,
                        50 + id as isize,
                        false,
                        sky,
                    );
                    bar = bar.child(bind_action(button, false, cx, move |this, _, cx| {
                        let explorer = &mut this.records.explorer;
                        explorer.panel.block = dest;
                        explorer.scroll.set_offset(Default::default());
                        cx.notify();
                    }));
                }
            }
            panel =
                panel.child(bar.child(text!(format!("{}–{} / {len}", shown.start + 1, shown.end))));
        }
        let count = match data {
            Data::Calendar(_) => shown.len(),
            Data::Trend(chart) => shown.len() + chart.ranks().len(),
        };
        for index in self.targets.len()..count {
            let focus = cx
                .focus_handle()
                .tab_index(60 + index as isize)
                .tab_stop(true);
            let anchor = ScrollAnchor::for_handle(self.scroll.clone());
            let reveal = anchor.clone();
            let subscription = cx.on_focus(&focus, window, move |view, window, cx| {
                if view.records.explorer.panel.mode == Mode::Calendar
                    && window.last_input_was_keyboard()
                {
                    reveal.scroll_to(window, cx);
                    window.on_next_frame(|window, _| window.refresh());
                }
            });
            self.targets.push(Target {
                focus,
                anchor,
                _reveal: subscription,
            });
        }
        if let Some(index) = invoker
            && self.controls[self.panel.mode as usize].is_focused(window)
        {
            window.focus(&self.targets[index].focus, cx);
            let scroll = self.scroll.clone();
            let offset = self.panel.offset;
            scroll.set_offset(offset);
            window.on_next_frame(move |window, _| {
                scroll.set_offset(offset);
                window.refresh();
            });
        }
        let mut body = div()
            .id("record-breakdown")
            .accessibility_id("record-breakdown")
            .role(gpui::Role::Group)
            .aria_label(p.tr("记录分布", "Record distribution"))
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll);
        let view = plot::View {
            p,
            sky,
            targets: &self.targets,
            reveal_target: self.reveal_target,
            focused: self
                .targets
                .iter()
                .position(|target| target.focus.is_focused(window)),
            scroll: &self.scroll,
            selection,
            cx,
        };
        body = body.child(match data {
            Data::Calendar(calendar) => {
                let cell_width = sky.metrics.text(76.).max(sky.metrics.target());
                let columns = ((f32::from(width) + 4.) / (f32::from(cell_width) + 4.)) as usize;
                view.calendar(calendar, shown, columns.clamp(1, 7))
            }
            Data::Trend(plot) => view.trend(
                plot,
                shown,
                width < sky.metrics.text(720.).max(px(720.))
                    || window.viewport_size().width < px(1160.),
            ),
        });
        panel.child(body)
    }
}
