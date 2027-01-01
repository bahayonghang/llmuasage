mod basis;
mod choices;
mod granularity;
mod stack;
mod trend;
mod update;
pub(super) use update::Update;

use std::sync::Arc;

use gpui::{
    AnyElement, Context, Div, FocusHandle, Role, ScrollHandle, Subscription, Window, div,
    prelude::*, px, rgb, text,
};
use llmusage::{
    SourceKind,
    query::{StatisticsRank, TrendGranularity, TrendOption, TrendUnit},
};

use super::{
    Control, Page, Workbench,
    controls::{Anchor, first_screen},
    live_status,
};
use crate::{
    model::{
        Cancel, LoadError,
        insights::{Basis, Insights},
    },
    overview,
    prefs::Preferences,
    readings::grouped,
    scope::Scope,
    theme::Sky,
};

/// How this run displays the trend. These choices outlive a range or page
/// change, and are never written to preferences.
#[derive(Default)]
struct View {
    granularity: TrendGranularity,
    /// A choice that the range could not honour, until the next choice or range.
    rejected: Option<TrendOption>,
    basis: Basis,
}

#[derive(Default)]
pub(super) struct State {
    pending: Option<Arc<Cancel>>,
    data: Option<Result<Insights, LoadError>>,
    resume: bool,
    view: View,
    // The selection and unit of the last accepted result, and what its range allows.
    shown: Option<(TrendGranularity, Option<TrendUnit>)>,
    options: Option<[TrendOption; 4]>,
    cursor: usize,
    scroll: ScrollHandle,
    controls: Option<Box<[Target; 11]>>,
    restore: Option<(Dimension, String, usize)>,
}

impl Drop for State {
    fn drop(&mut self) {
        self.stop();
    }
}

impl State {
    pub(super) fn stop(&mut self) {
        if let Some(cancel) = self.pending.take() {
            cancel.cancel();
        }
    }

    pub(super) fn pending(&self) -> bool {
        self.pending.is_some()
    }

    /// The chart on screen already answers the current selection.
    pub(super) fn complete(&self) -> bool {
        matches!(self.data, Some(Ok(_)))
            && self
                .shown
                .is_some_and(|(granularity, _)| granularity == self.view.granularity)
    }

    /// The chart on screen still answers an earlier selection.
    pub(super) fn outdated(&self) -> bool {
        matches!(self.data, Some(Ok(_))) && !self.complete()
    }

    fn begin(&mut self) -> Arc<Cancel> {
        self.stop();
        let ticket = Arc::new(Cancel::default());
        self.pending = Some(ticket.clone());
        ticket
    }

    /// Accepts the newest read only. A range that cannot honour the selection
    /// returns it to automatic, so the next refresh does not ask again.
    fn finish(&mut self, ticket: &Arc<Cancel>, result: Result<Insights, LoadError>) -> bool {
        if !self
            .pending
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, ticket))
        {
            return false;
        }
        self.pending = None;
        if let Ok(data) = &result {
            self.view.settle(data);
            if self.shown.is_none_or(|(_, unit)| unit != data.unit) {
                self.cursor = 0;
            }
            self.cursor = self.cursor.min(data.bands.len().saturating_sub(1));
            self.shown = Some((self.view.granularity, data.unit));
            self.options = Some(data.options);
        }
        self.data = Some(result);
        true
    }

    /// Drops everything that belongs to one range, and keeps the display choices.
    fn clear(&mut self) {
        self.restore = None;
        self.resume = false;
        self.options = None;
        self.view.rejected = None;
        self.reset_distribution();
    }

    pub(super) fn reset_distribution(&mut self) {
        self.stop();
        self.data = None;
    }
}

// One chart followed by the five possible named rows in each ranking. Keep
// keyboard targets stable across language, theme and data refreshes.
struct Target {
    focus: FocusHandle,
    anchor: Anchor,
    name_scroll: ScrollHandle,
    _reveal: Subscription,
}

impl Target {
    fn new(
        index: usize,
        scroll: &ScrollHandle,
        window: &mut Window,
        cx: &mut Context<Workbench>,
    ) -> Self {
        let focus = cx
            .focus_handle()
            .tab_index(40 + index as isize)
            .tab_stop(true);
        let anchor = Anchor::new(scroll);
        let reveal = anchor.clone();
        let name_scroll = ScrollHandle::new();
        let reset = name_scroll.clone();
        let subscription = cx.on_focus(&focus, window, move |_, window, _| {
            reset.set_offset(Default::default());
            if window.last_input_was_keyboard() {
                reveal.reveal(window);
            }
        });
        Self {
            focus,
            anchor,
            name_scroll,
            _reveal: subscription,
        }
    }
}

#[derive(Clone, Copy)]
enum Dimension {
    Source,
    Model,
}

impl Dimension {
    fn key(self, scope: &mut Scope) -> &mut String {
        match self {
            Self::Source => &mut scope.source,
            Self::Model => &mut scope.model,
        }
    }

    fn label(self, active: bool, prefs: Preferences) -> &'static str {
        match (self, active) {
            (Self::Source, false) => prefs.tr("筛选来源", "Filter source"),
            (Self::Source, true) => prefs.tr("清除来源", "Clear source"),
            (Self::Model, false) => prefs.tr("筛选模型", "Filter model"),
            (Self::Model, true) => prefs.tr("清除模型", "Clear model"),
        }
    }
}

impl Workbench {
    pub(super) fn leave_insights(&mut self) {
        self.insights.clear();
    }

    pub(super) fn suspend_overview(&mut self) {
        // Settings retains visible readings, never outstanding consumers.
        self.insights.resume = self.pending.take().is_some() || self.insights.pending();
        self.generation += 1;
        self.insights.stop();
    }

    pub(super) fn resume_overview(&mut self) -> bool {
        std::mem::take(&mut self.insights.resume)
    }

    pub(super) fn load_insights(&mut self, manual: bool, cx: &mut Context<Self>) {
        if manual {
            if self.pending.is_some() || self.stale.is_some() {
                return;
            }
            self.insights.restore = None;
            self.insights.reset_distribution();
        }
        let Some(Ok(summary)) = &self.summary else {
            return;
        };
        if summary.events == 0 || summary.revision.is_none() {
            return;
        }
        let reader = self.reader.clone();
        let paths = self.paths.clone();
        let scope = self.scope.clone();
        let cutoff = self.cutoff;
        let summary = summary.clone();
        self.timer = None;
        let ticket = self.insights.begin();
        let task = ticket.clone();
        let granularity = self.insights.view.granularity;
        let read = cx.background_spawn(async move {
            reader.insights(&paths, scope, cutoff, granularity, summary, &task)
        });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |view, cx| {
                let changed = matches!(result, Err(LoadError::Changed));
                if !view.insights.finish(&ticket, result) {
                    return;
                }
                if changed {
                    view.stale = Some(LoadError::Changed);
                }
                view.schedule(cx);
                cx.notify();
            });
        })
        .detach();
        if manual {
            cx.notify();
        }
    }

    /// The window has no room for two columns, in the rankings or anywhere else.
    fn stacks(sky: Sky, window: &Window) -> bool {
        window.viewport_size().width < sky.metrics.text(1060.).max(px(1060.))
    }

    /// The applied scope sits beside the ranges, where it costs the page no height.
    pub(super) fn scope_beside(&self, sky: Sky, window: &Window) -> bool {
        self.page == Page::Overview && !self.export.previewing() && !Self::stacks(sky, window)
    }

    pub(super) fn overview_ranges(&self, ranges: Div, sky: Sky, window: &Window) -> Div {
        if !self.scope_beside(sky, window) {
            return ranges;
        }
        let data = self.summary.as_ref().and_then(|data| data.as_ref().ok());
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(sky.metrics.gap(16.))
            .child(ranges)
            .child(
                data.map_or_else(div, |data| overview::applied_scope(data, self.prefs, sky))
                    .flex_1()
                    .min_w_0()
                    .text_color(rgb(sky.secondary))
                    .children(
                        self.refresh_notice()
                            .map(|notice| live_status("refresh-status", notice).min_w_0()),
                    ),
            )
    }

    pub(super) fn render_insights(
        &mut self,
        sky: Sky,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.prefs;
        let stack = Self::stacks(sky, window);
        let page = div()
            .id("overview")
            .accessibility_id("overview-viewport")
            .role(Role::Group)
            .aria_label(p.tr("总览内容", "Overview content"))
            .track_scroll(&self.insights.scroll);
        // The sheet has a border on one side and the same padding on both.
        let rail = sky.metrics.rail(self.collapsed(window));
        let width = window.viewport_size().width - rail - sky.metrics.gap(20.) * 2. - px(1.);
        let summary = overview::summary(
            self.summary.as_ref(),
            p,
            sky,
            &self.font,
            width,
            !self.export.previewing() && !self.scope_beside(sky, window),
        );
        let scrolling = |page: gpui::Stateful<Div>, content: Div| {
            page.flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(content)
                .into_any_element()
        };
        let content = div()
            .flex()
            .flex_col()
            .pt(sky.metrics.gap(12.))
            .gap(sky.metrics.gap(8.))
            .children(self.granularity_bar(sky, cx));
        let section =
            match &self.insights.data {
                None if self.insights.pending.is_some() => {
                    let label = p.tr("正在读取趋势和排行…", "Loading trend and rankings…");
                    content.child(
                        div()
                            .id("trend-loading")
                            .role(Role::Status)
                            .aria_label(label)
                            .child(label),
                    )
                }
                None if self.syncing() => {
                    content.child(text!(p.tr(
                        "正在同步。以上为已提交记录，同步结束后刷新总览和排行。",
                        "Sync in progress. Committed records shown. Overview and rankings refresh when sync ends."
                    )))
                }
                None => return scrolling(page, summary),
                Some(Err(error)) => self.retry_prompt(content, *error, sky, cx),
                Some(Ok(data)) => {
                    let targets = self.insights.controls.get_or_insert_with(|| {
                        Box::new(std::array::from_fn(|index| {
                            Target::new(index, &self.insights.scroll, window, cx)
                        }))
                    });
                    // Filtering moves a named row to the first slot. Clearing it
                    // can put the same row back anywhere among the five leaders.
                    if let Some((dimension, key, old)) = self.insights.restore.take()
                        && targets[old].focus.is_focused(window)
                    {
                        let (start, rows) = match dimension {
                            Dimension::Source => (1, &data.sources),
                            Dimension::Model => (6, &data.models),
                        };
                        let next = rows
                            .iter()
                            .position(|row| row.name.as_ref() == Some(&key))
                            .map_or(0, |i| start + i);
                        window.focus(&targets[next].focus, cx);
                    }
                    let anchor = self.summary.as_ref()
                        .and_then(|s| overview::rolling_anchor(s.as_ref().ok()?, p));
                    let plot = trend::chart(
                        trend::Chart {
                            data,
                            index: self.insights.cursor,
                            basis: self.insights.view.basis,
                            cutoff: anchor,
                            narrow: stack,
                            target: &targets[0],
                        },
                        p,
                        sky,
                        cx,
                    );
                    let rankings = div()
                        .flex()
                        .when(stack, |list| list.flex_col())
                        .pt(sky.metrics.gap(16.))
                        .gap(sky.metrics.gap(if stack { 16. } else { 24. }))
                        .children(
                            [
                                self.ranking(Dimension::Source, &data.sources, sky, window, cx),
                                self.ranking(Dimension::Model, &data.models, sky, window, cx),
                            ]
                            .map(|list| list.min_w_0().when(!stack, |list| list.flex_1())),
                        );
                    let first = div()
                        .flex()
                        .flex_col()
                        .child(summary.flex_shrink_0())
                        .child(content.flex_grow(1.).flex_shrink_0().child(plot));
                    return first_screen(page, first, rankings, trend::spare(sky))
                        .into_any_element();
                }
            };
        scrolling(page, summary.child(section))
    }

    fn retry_prompt(&self, content: Div, error: LoadError, sky: Sky, cx: &Context<Self>) -> Div {
        let p = self.prefs;
        let changed = error == LoadError::Changed || self.stale.is_some();
        let retry = if changed {
            p.tr("重新读取总览", "Reload overview")
        } else {
            p.tr("重试趋势和排行", "Retry trend and rankings")
        };
        let reason = format!(
            "{} · {}",
            p.tr("趋势和排行不可用", "Trend and rankings unavailable"),
            error.message(p)
        );
        let button = self
            .actions
            .button(cx, "retry-insights", retry, 40, false, sky)
            .accessibility_id("retry-insights")
            .on_click(cx.listener(move |view, _, window, cx| {
                // The retry button leaves the tree before the next key.
                window.focus(&view.focus[Control::Refresh as usize], cx);
                if changed {
                    // A distribution cannot be appended to a different snapshot.
                    view.load(cx);
                } else {
                    view.load_insights(true, cx);
                }
            }));
        content.child(
            div()
                .flex()
                .flex_wrap()
                .gap(sky.metrics.gap(12.))
                .items_center()
                .child(
                    div()
                        .id("trend-error")
                        .role(Role::Status)
                        .aria_label(reason.clone())
                        .child(text!(reason)),
                )
                .child(button),
        )
    }

    fn ranking(
        &self,
        dimension: Dimension,
        rows: &[StatisticsRank],
        sky: Sky,
        window: &Window,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let p = self.prefs;
        let (start, title, other, current) = match dimension {
            Dimension::Source => (
                1,
                p.tr("来源", "Sources"),
                p.tr("其余来源", "Other sources"),
                &self.scope.source,
            ),
            Dimension::Model => (
                6,
                p.tr("模型", "Models"),
                p.tr("其余模型", "Other models"),
                &self.scope.model,
            ),
        };
        let controls = self.insights.controls.as_ref().unwrap();
        let mut list = div().flex().flex_col().child(
            div()
                .flex()
                .justify_between()
                .px(sky.metrics.gap(8.))
                .child(sky.section(title))
                .child(div().text_color(rgb(sky.secondary)).child("Token")),
        );
        for (index, row) in rows.iter().enumerate() {
            let value = div()
                .font_family(sky.numbers)
                .flex_shrink_0()
                .child(text!(grouped(row.metrics.total_tokens as u64)));
            let line = div()
                .id(("rank", index))
                .flex()
                .items_center()
                .gap(sky.metrics.gap(8.))
                .min_h(sky.metrics.target())
                .px(sky.metrics.gap(8.));
            let Some(name) = row.name.as_ref().filter(|name| !name.is_empty()) else {
                // The synthetic remainder has no sixth focus slot.
                let label = if row.name.is_none() {
                    other
                } else {
                    p.tr("未命名", "Unnamed")
                };
                list = list.child(
                    line.text_color(rgb(sky.secondary))
                        .child(div().flex_1().min_w_0().child(text!(label)))
                        .child(value),
                );
                continue;
            };
            let target = &controls[start + index];
            let scroll = target.name_scroll.clone();
            let id = match dimension {
                Dimension::Source => format!("overview-source-{index}"),
                Dimension::Model => format!("overview-model-{index}"),
            };
            let line = line
                .accessibility_id(id)
                .track_focus(&target.focus)
                .relative()
                .child(target.anchor.mark())
                .aria_keyshortcuts("ArrowLeft ArrowRight Home End")
                .aria_description(p.tr(
                    "左右方向键滚动名称，Home 和 End 查看首尾",
                    "Use Left and Right to scroll the name, Home and End for either end",
                ))
                .aria_value(format!(
                    "{} Token",
                    grouped(row.metrics.total_tokens as u64)
                ))
                .border_2()
                .border_color(gpui::transparent_black())
                .rounded(px(8.))
                .focus(move |s| sky.focus_outline(s))
                .on_key_down(cx.listener(move |_, event: &gpui::KeyDownEvent, _, cx| {
                    if super::controls::scroll_identifier(&scroll, &event.keystroke.key) {
                        cx.stop_propagation();
                        cx.notify();
                    }
                }));
            // Historical IDs remain readable even though applying them would
            // fail validation or silently trim a different filter value.
            let selectable = name.trim() == name
                && (matches!(dimension, Dimension::Model) || SourceKind::parse_id(name).is_some());
            let line = if selectable {
                let active = current == name;
                let key = name.clone();
                line.role(Role::Button)
                    .aria_label(format!("{} · {name}", dimension.label(active, p)))
                    .when(active, |row| {
                        row.bg(rgb(sky.input_wash))
                            .text_color(rgb(sky.input))
                            .child(text!(p.tr("清除", "Clear")))
                    })
                    .hover(move |s| s.bg(rgb(sky.input_wash)).text_color(rgb(sky.input)))
                    .active(move |s| s.bg(rgb(sky.rail)).text_color(rgb(sky.ink)))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        let mut scope = view.scope.clone();
                        let selected = dimension.key(&mut scope);
                        if active {
                            selected.clear();
                        } else {
                            selected.clone_from(&key);
                        }
                        view.insights.cursor = 0;
                        view.apply(scope, cx);
                        view.insights.restore = Some((dimension, key.clone(), start + index));
                    }))
            } else {
                line.role(Role::Group)
                    .aria_label(format!(
                        "{} · {name}",
                        p.tr("历史标识，只读", "Historical ID, read only")
                    ))
                    .text_color(rgb(sky.secondary))
            };
            let label = div().flex_1().min_w_0();
            let label = if target.focus.is_focused(window) {
                label
                    .id("rank-name")
                    .track_scroll(&target.name_scroll)
                    .overflow_x_scroll()
                    .whitespace_nowrap()
                    .flex()
                    .child(div().flex_shrink_0().child(text!(name.clone())))
                    .into_any_element()
            } else {
                label
                    .truncate()
                    .child(text!(name.clone()))
                    .into_any_element()
            };
            list = list.child(line.child(label).child(value));
        }
        // 按维度隔离标题和所有行；第六行“其余”没有对应的焦点槽位。
        list.id(("ranking", dimension as usize))
    }
}
