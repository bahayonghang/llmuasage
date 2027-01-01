mod calendar;
mod picker;
pub(super) use calendar::Calendar;
use picker::{Catalog, Picker};
use std::sync::Arc;

use gpui::{
    App, Context, Div, FocusHandle, FontWeight, Role, SharedString, WeakFocusHandle, Window, div,
    prelude::*, px, rgb, text,
};

use super::{Control, Slot, Workbench, controls::Reveal, field::Field, icon::Icon};
use crate::{
    model::{Cancel, LoadError, Options},
    prefs::Preferences,
    scope::{InvalidFilter, Scope},
    theme::Sky,
};

const PERIODS: [(&str, &str, &str); 6] = [
    ("today", "今天", "Today"),
    ("rolling24h", "滚动 24 小时", "Last 24 h"),
    ("7d", "7 天", "7 days"),
    ("30d", "30 天", "30 days"),
    ("all", "全部", "All"),
    ("custom", "自定义", "Custom"),
];

// Ranges and the value picker replace each other below the same toolbar.
fn first_body() -> isize {
    Slot::Body.order()
}

fn range_order(index: usize) -> isize {
    // The editor shows a read-only applied scope before the draft ranges.
    first_body() + 1 + index as isize
}

pub(super) fn scope_order() -> isize {
    range_order(PERIODS.len())
}

pub(super) struct RangeFocus([FocusHandle; PERIODS.len()]);

impl RangeFocus {
    pub(super) fn revealed(&self, reveal: &super::controls::Reveal) -> bool {
        self.0.iter().any(|focus| reveal.targets(focus))
    }

    pub(super) fn new(cx: &App) -> Self {
        Self(std::array::from_fn(|index| {
            cx.focus_handle()
                .tab_index(range_order(index))
                .tab_stop(true)
        }))
    }
}

impl Scope {
    fn select(&mut self, preset: &str) {
        self.preset = preset.to_owned();
        if preset != "custom" {
            self.since.clear();
            self.until.clear();
        }
    }

    pub(crate) fn has_constraints(&self) -> bool {
        self.preset != "all"
            || [&self.source, &self.model, &self.host_id, &self.project_hash]
                .iter()
                .any(|s| !s.is_empty())
    }

    pub(crate) fn period_label(&self, prefs: Preferences) -> String {
        match self.preset.as_str() {
            "custom" => format!(
                "{} → {}",
                if self.since.is_empty() {
                    prefs.tr("不限", "Any")
                } else {
                    &self.since
                },
                if self.until.is_empty() {
                    prefs.tr("不限", "Any")
                } else {
                    &self.until
                }
            ),
            "1d" => prefs.tr("昨天和今天", "Yesterday and today").into(),
            "all" => prefs.tr("全部时间", "All time").into(),
            _ => PERIODS
                .iter()
                .find(|p| p.0 == self.preset)
                .map_or_else(|| self.preset.clone(), |p| prefs.tr(p.1, p.2).into()),
        }
    }
}

impl InvalidFilter {
    /// 完整筛选表单与日历浮层共用的更正提示。
    fn advice(self, p: Preferences) -> &'static str {
        match self {
            Self::Since | Self::Until => p.tr(
                "请使用有效日期 YYYY-MM-DD。",
                "Use a valid date in YYYY-MM-DD format.",
            ),
            Self::DateOrder => p.tr(
                "结束日期不能早于开始日期。",
                "The end date must not precede the start date.",
            ),
            Self::Source => p.tr("请选择有效来源。", "Choose a valid source."),
            Self::Timezone => p.tr(
                "请输入 IANA 时区、UTC 或 local。",
                "Enter an IANA time zone, UTC or local.",
            ),
            _ => p.tr("时间范围无效。", "Invalid time range."),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Dimension {
    Since,
    Until,
    Source,
    Model,
    Host,
    Project,
    Zone,
}

impl Dimension {
    const ALL: [Self; 7] = [
        Self::Since,
        Self::Until,
        Self::Source,
        Self::Model,
        Self::Host,
        Self::Project,
        Self::Zone,
    ];

    fn id(self) -> &'static str {
        match self {
            Self::Since => "filter-since",
            Self::Until => "filter-until",
            Self::Source => "filter-source",
            Self::Model => "filter-model",
            Self::Host => "filter-host",
            Self::Project => "filter-project",
            Self::Zone => "filter-zone",
        }
    }

    fn invalid(error: InvalidFilter) -> Option<Self> {
        match error {
            InvalidFilter::Since => Some(Self::Since),
            InvalidFilter::Until | InvalidFilter::DateOrder => Some(Self::Until),
            InvalidFilter::Source => Some(Self::Source),
            InvalidFilter::Timezone => Some(Self::Zone),
            InvalidFilter::Preset | InvalidFilter::Cutoff => None,
        }
    }

    fn order(self) -> isize {
        scope_order() + 1 + self as isize
    }

    fn label(self, p: Preferences) -> &'static str {
        match self {
            Self::Since => p.tr("开始日期", "From"),
            Self::Until => p.tr("结束日期", "Through"),
            Self::Source => p.tr("来源", "Source"),
            Self::Model => p.tr("模型", "Model"),
            Self::Host => p.tr("主机", "Host"),
            Self::Project => p.tr("项目", "Project"),
            Self::Zone => p.tr("报告时区", "Report time zone"),
        }
    }
    fn key(self) -> fn(&mut Scope) -> &mut String {
        match self {
            Self::Since => |s| &mut s.since,
            Self::Until => |s| &mut s.until,
            Self::Source => |s| &mut s.source,
            Self::Model => |s| &mut s.model,
            Self::Host => |s| &mut s.host_id,
            Self::Project => |s| &mut s.project_hash,
            Self::Zone => |s| &mut s.timezone,
        }
    }
}

pub(super) struct Editor {
    scroll: gpui::ScrollHandle,
    invoker: WeakFocusHandle,
    pub(super) applied: FocusHandle,
    triggers: [FocusHandle; Dimension::ALL.len()],
    actions: [FocusHandle; 3],
    draft: Scope,
    loading: Arc<Cancel>,
    options: Option<Result<Catalog, LoadError>>,
    picker: Option<Picker>,
    invalid: Option<InvalidFilter>,
}

impl Drop for Editor {
    fn drop(&mut self) {
        self.loading.cancel();
    }
}

pub(super) fn check_slot(sky: Sky, checked: bool) -> Div {
    let size = sky.metrics.px(18.);
    div()
        .flex_shrink_0()
        .size(size)
        .mr(sky.metrics.gap(4.))
        .when(checked, |slot| slot.child(Icon::Done.sized(size)))
}

pub(super) fn action(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    order: isize,
    active: bool,
    sky: Sky,
) -> gpui::Stateful<Div> {
    action_with_availability(id, label, order, active, true, sky)
}

pub(super) fn action_with_availability(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    order: isize,
    active: bool,
    enabled: bool,
    sky: Sky,
) -> gpui::Stateful<Div> {
    let label = label.into();
    div()
        .id(id)
        .tab_index(order)
        .role(Role::Button)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .h(sky.metrics.target())
        .min_w(sky.metrics.target())
        .px(px(8.))
        .rounded(px(8.))
        .border_2()
        .border_color(gpui::transparent_black())
        // GPUI 在焦点样式之后应用悬停和按压样式，禁用时不注册这两种反馈。
        .when(!enabled, |el| {
            el.cursor_not_allowed().text_color(rgb(sky.secondary))
        })
        .when(active, |el| {
            el.font_weight(FontWeight::SEMIBOLD)
                .child(check_slot(sky, true))
        })
        .when(active && (enabled || sky.high_contrast), |el| {
            el.bg(rgb(sky.input_wash)).text_color(rgb(sky.input))
        })
        .when(enabled && sky.high_contrast, |el| {
            // A picker can move this button under the pointer between text
            // layout and paint. Keep each system foreground and fill together.
            el.hover(move |s| {
                let s = s.rounded(px(12.));
                if active {
                    s
                } else {
                    s.border_color(rgb(sky.focus))
                }
            })
            .active(|s| s.rounded(px(2.)))
        })
        .when(enabled && !sky.high_contrast, |el| {
            el.hover(move |s| s.bg(rgb(sky.input_wash)).text_color(rgb(sky.input)))
        })
        .focus(move |s| sky.focus_outline(s))
        .child(
            div()
                .min_w_0()
                .truncate()
                .when(!enabled && sky.high_contrast, |mut el| {
                    el.text_style().strikethrough = Some(gpui::StrikethroughStyle {
                        thickness: px(2.),
                        color: None,
                    });
                    el
                })
                .child(label),
        )
}

impl Workbench {
    pub(super) fn open_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 表单会换掉时间范围栏，先收起日历并让焦点回到“自定义”。
        self.close_popover(window, cx);
        let filters = &self.focus[Control::Filters as usize];
        let invoker = self.panel_invoker(window, filters, cx);
        window.focus(filters, cx);
        self.export.clear();
        self.editor = Some(Editor {
            scroll: gpui::ScrollHandle::default(),
            invoker,
            applied: cx.focus_handle().tab_index(first_body()).tab_stop(true),
            triggers: Dimension::ALL
                .map(|dim| cx.focus_handle().tab_index(dim.order()).tab_stop(true)),
            actions: [40, 41, 42].map(|order| cx.focus_handle().tab_index(order).tab_stop(true)),
            draft: self.scope.clone(),
            loading: Default::default(),
            options: None,
            picker: None,
            invalid: None,
        });
        self.reload_options(cx);
    }

    // The editor owns the draft, independently of each bounded history read.
    // A superseded completion may belong to the very same open editor.
    pub(super) fn reload_options(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        editor.loading.cancel();
        let loading = Arc::new(Cancel::default());
        editor.loading = loading.clone();
        let prior = editor.options.take().and_then(Result::ok);
        let paths = self.paths.clone();
        let reader = self.reader.clone();
        let task = loading.clone();
        let read = cx.background_spawn(async move {
            if let Some(catalog) = prior
                && reader.current_revision(&paths).as_ref().ok() == Some(&catalog.revision)
            {
                return Ok(catalog);
            }
            reader.options(&paths, &task).map(Catalog::from)
        });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |view, cx| {
                if let Some(editor) = &mut view.editor
                    && Arc::ptr_eq(&loading, &editor.loading)
                {
                    editor.options = Some(result);
                    editor.update_picker(cx);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn close_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = self.editor.take() {
            let invoker = editor.invoker.upgrade();
            let filters = &self.focus[Control::Filters as usize];
            window.focus(invoker.as_ref().unwrap_or(filters), cx);
            cx.notify();
        }
    }

    pub(super) fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &self.editor else {
            cx.propagate();
            return;
        };
        match &editor.picker {
            Some(picker) if picker.composing(cx) => cx.propagate(),
            Some(_) => self.close_picker(None, window, cx),
            None => self.close_editor(window, cx),
        }
    }

    pub(super) fn quick_ranges(&self, sky: Sky, cx: &Context<Self>) -> Div {
        let p = self.prefs;
        let selected = self.editor.as_ref().map_or(&self.scope, |e| &e.draft);
        div().flex().flex_shrink_0().max_w_full().child(
            div()
                .id("time-ranges")
                .max_w_full()
                .role(Role::RadioGroup)
                .aria_label(p.tr("时间范围", "Time range"))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(4.))
                .bg(rgb(sky.rail))
                .rounded(px(8.))
                .p(px(4.))
                .children(PERIODS.into_iter().enumerate().map(|(idx, (id, zh, en))| {
                    let button = sky
                        .selection(
                            id,
                            p.tr(zh, en),
                            Role::RadioButton,
                            id == selected.preset,
                            false,
                        )
                        .track_focus(&self.range_focus.0[idx]);
                    // 表单里的“自定义”只改草稿，报表上的才就地打开日历。
                    if id == "custom" && self.editor.is_none() {
                        let trigger = button.on_click(cx.listener(move |view, _, window, cx| {
                            let trigger = view.range_focus.0[idx].clone();
                            view.open_calendar(&trigger, window, cx);
                        }));
                        return self.calendar_trigger(trigger, &self.range_focus.0[idx], sky, cx);
                    }
                    button
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if let Some(editor) = &mut view.editor {
                                editor.draft.select(id);
                                editor.invalid = None;
                                cx.notify();
                            } else if view.scope.preset != id {
                                let mut scope = view.scope.clone();
                                scope.select(id);
                                view.apply(scope, cx);
                            }
                        }))
                        .into_any_element()
                })),
        )
    }

    fn close_picker(&mut self, value: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.editor
            && let Some(picker) = editor.picker.take()
        {
            if let Some(value) = value {
                *picker.dimension.key()(&mut editor.draft) = value.to_owned();
                editor.invalid = None;
            }
            window.focus(&editor.triggers[picker.dimension as usize], cx);
            cx.notify();
        }
    }

    fn apply_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        if let Err(error) = editor.draft.validate() {
            editor.invalid = Some(error);
            if let Some(dim) = Dimension::invalid(error) {
                window.focus(&editor.triggers[dim as usize], cx);
            }
            cx.notify();
            return;
        }
        let scope = std::mem::take(&mut editor.draft);
        self.close_editor(window, cx);
        self.apply(scope, cx);
    }

    pub(super) fn filter_editor(&mut self, sky: Sky, cx: &Context<Self>) -> Div {
        let p = self.prefs;
        if let Some(editor) = &self.editor
            && let Some(picker) = &editor.picker
        {
            return Self::render_picker(p, editor, picker, sky, cx);
        }
        let ranges = self.quick_ranges(sky, cx);
        let applied = self.applied_scope(sky, cx);
        let editor = self.editor.as_mut().expect("open filter editor");
        if self.range_focus.revealed(&self.reveal) || self.reveal.targets(&editor.applied) {
            editor.scroll.set_offset(Default::default());
        }
        let mut fields = div().flex().flex_col().gap(sky.metrics.gap(8.));
        let mut reveal = None;
        let mut row = 0;
        for [left, right] in [
            [Dimension::Since, Dimension::Until],
            [Dimension::Source, Dimension::Model],
            [Dimension::Host, Dimension::Project],
        ] {
            if matches!(left, Dimension::Since) && editor.draft.preset != "custom" {
                continue;
            }
            let mut pair = div().flex().gap(sky.metrics.gap(12.)).w_full();
            for dim in [left, right] {
                if self.reveal.targets(&editor.triggers[dim as usize]) {
                    reveal = Some(row);
                }
                pair = pair.child(dimension_button(dim, editor, p, sky, cx));
            }
            fields = fields.child(pair);
            row += 1;
        }
        if self
            .reveal
            .targets(&editor.triggers[Dimension::Zone as usize])
        {
            reveal = Some(row);
        }
        fields = fields.child(dimension_button(Dimension::Zone, editor, p, sky, cx));
        let fields = Reveal::child(fields, reveal, &editor.scroll);
        let status = match editor.options.as_ref() {
            None => Some(p.tr("正在读取可选值…", "Loading choices…")),
            Some(Err(error)) => Some(error.message(p)),
            Some(Ok(_)) => None,
        };
        let invalid = editor.invalid.map(|error| error.advice(p));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap(px(12.))
            .child(
                div()
                    .id("filter-form")
                    .track_scroll(&editor.scroll)
                    .flex_1()
                    .min_h_0()
                    .bg(rgb(sky.sheet))
                    .border_1()
                    .border_color(rgb(sky.divider))
                    .rounded(px(8.))
                    .p(sky.metrics.gap(12.))
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(sky.metrics.gap(16.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(sky.metrics.gap(8.))
                                    .min_w_0()
                                    .child(div().flex_shrink_0().child(p.tr("已应用", "Applied")))
                                    .child(applied),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(sky.metrics.gap(4.))
                                    .child(sky.section(p.tr("筛选草稿", "Draft filters")))
                                    .child(ranges),
                            )
                            .child(fields)
                            .when_some(status, |el, s| el.child(text!(s))),
                    ),
            )
            .when_some(invalid, |el, msg| {
                el.child(
                    div()
                        .id("invalid")
                        .role(Role::Status)
                        .aria_label(msg)
                        .child(msg),
                )
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_t_1()
                    .border_color(rgb(sky.divider))
                    .pt(px(12.))
                    .child(
                        action("reset", p.tr("清除筛选", "Clear filters"), 40, false, sky)
                            .track_focus(&editor.actions[0])
                            .on_click(cx.listener(|view, _, _, cx| {
                                if let Some(editor) = &mut view.editor {
                                    editor.draft = Scope::default();
                                    editor.invalid = None;
                                    cx.notify();
                                }
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(
                                action("cancel", p.tr("取消", "Cancel"), 41, false, sky)
                                    .track_focus(&editor.actions[1])
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.close_editor(window, cx)
                                    })),
                            )
                            .child(
                                sky.primary(
                                    "filter-apply",
                                    p.tr("应用", "Apply"),
                                    &editor.actions[2],
                                )
                                .on_click(
                                    cx.listener(|view, _, window, cx| {
                                        view.apply_editor(window, cx)
                                    }),
                                ),
                            ),
                    ),
            )
    }
}

fn dimension_button(
    dim: Dimension,
    editor: &mut Editor,
    p: Preferences,
    sky: Sky,
    cx: &Context<Workbench>,
) -> Div {
    let value = dim.key()(&mut editor.draft);
    let label = if value.is_empty() {
        p.tr("不限", "Any").to_owned()
    } else {
        editor
            .options
            .as_ref()
            .and_then(|o| o.as_ref().ok())
            .and_then(|opts| opts.name(dim, value))
            .unwrap_or_else(|| value.clone())
    };
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .flex_col()
        .gap(px(4.))
        .child(text!(id = ("dimension-label", dim as usize), dim.label(p)))
        .child(
            action(
                ("dimension", dim as usize),
                label.to_owned(),
                dim.order(),
                false,
                sky,
            )
            .accessibility_id(dim.id())
            .track_focus(&editor.triggers[dim as usize])
            .w_full()
            .justify_start()
            .aria_label(format!("{} · {}", dim.label(p), label))
            .bg(rgb(sky.sheet))
            .border_color(rgb(sky.secondary))
            .when(
                editor.invalid.and_then(Dimension::invalid) == Some(dim),
                |el| {
                    el.bg(rgb(sky.input_wash))
                        .text_color(rgb(sky.input))
                        .border_color(rgb(sky.input))
                        .aria_description(p.tr("请修正此项", "Correct this field"))
                },
            )
            .on_click(cx.listener(move |view, _, window, cx| view.edit_value(dim, window, cx))),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tab_from_export_reaches_every_range_before_page_or_editor_controls() {
        // Export is last in the header; Usage and Status start their controls at 30.
        let mut previous = Slot::Export.order();
        for (index, (id, _, _)) in PERIODS.iter().enumerate() {
            let order = range_order(index);
            assert!(previous < order && order < 30, "{id}");
            previous = order;
        }
        assert!(previous < scope_order() && scope_order() < 30);
        for dim in [
            Dimension::Since,
            Dimension::Until,
            Dimension::Source,
            Dimension::Model,
            Dimension::Host,
            Dimension::Project,
            Dimension::Zone,
        ] {
            assert!(previous < dim.order() && dim.order() + 3 < 40);
            previous = dim.order();
        }
    }
}
