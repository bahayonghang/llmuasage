use std::sync::Arc;

use gpui::{
    App, Context, Div, Entity, FocusHandle, FontWeight, Role, SharedString, Subscription,
    WeakFocusHandle, Window, div, prelude::*, px, rgb, text,
};

use super::{Control, Slot, Workbench, field::Field};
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
    first_body() + index as isize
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

#[derive(Clone, Copy)]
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

    fn order(self) -> isize {
        first_body() + PERIODS.len() as isize + self as isize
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
    fn options(self, o: &Options) -> &[(String, String)] {
        match self {
            Self::Source => &o.sources,
            Self::Model => &o.models,
            Self::Host => &o.hosts,
            Self::Project => &o.projects,
            _ => &[],
        }
    }
}

struct Picker {
    actions: super::controls::CommandStops,
    scroll: gpui::ScrollHandle,
    dimension: Dimension,
    field: Entity<Field>,
    _observe: Subscription,
}

pub(super) struct Editor {
    scroll: gpui::ScrollHandle,
    invoker: WeakFocusHandle,
    triggers: [FocusHandle; Dimension::ALL.len()],
    actions: [FocusHandle; 3],
    draft: Scope,
    loading: Arc<Cancel>,
    options: Option<Result<Options, LoadError>>,
    picker: Option<Picker>,
    invalid: Option<InvalidFilter>,
}

impl Drop for Editor {
    fn drop(&mut self) {
        self.loading.cancel();
    }
}

pub(super) fn action(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    order: isize,
    active: bool,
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
        .cursor_pointer()
        .when(active, |el| {
            el.bg(rgb(sky.input_wash))
                .text_color(rgb(sky.input))
                .font_weight(FontWeight::SEMIBOLD)
                .child("✓ ")
        })
        .when(sky.high_contrast, |el| {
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
        .when(!sky.high_contrast, |el| {
            el.hover(move |s| s.bg(rgb(sky.input_wash)).text_color(rgb(sky.input)))
        })
        .focus(move |s| sky.focus_outline(s))
        .child(div().min_w_0().truncate().child(label))
}

impl Workbench {
    pub(super) fn open_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let filters = &self.focus[Control::Filters as usize];
        let invoker = self.panel_invoker(window, filters, cx);
        window.focus(filters, cx);
        self.start_editor(invoker, cx);
    }

    fn start_editor(&mut self, invoker: WeakFocusHandle, cx: &mut Context<Self>) {
        self.export.clear();
        let loading = Arc::new(Cancel::default());
        self.editor = Some(Editor {
            scroll: gpui::ScrollHandle::default(),
            invoker,
            triggers: Dimension::ALL
                .map(|dim| cx.focus_handle().tab_index(dim.order()).tab_stop(true)),
            actions: [40, 41, 42].map(|order| cx.focus_handle().tab_index(order).tab_stop(true)),
            draft: self.scope.clone(),
            loading: loading.clone(),
            options: None,
            picker: None,
            invalid: None,
        });
        let paths = self.paths.clone();
        let reader = self.reader.clone();
        let task = loading.clone();
        let read = cx.background_spawn(async move { reader.options(&paths, &task) });
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |view, cx| {
                if let Some(editor) = &mut view.editor
                    && Arc::ptr_eq(&loading, &editor.loading)
                {
                    editor.options = Some(result);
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
        match &self.editor {
            Some(editor) if editor.picker.is_some() => self.close_picker(None, window, cx),
            Some(_) => self.close_editor(window, cx),
            None => cx.propagate(),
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
                    sky.selection(
                        id,
                        p.tr(zh, en),
                        Role::RadioButton,
                        id == selected.preset,
                        false,
                    )
                    .track_focus(&self.range_focus.0[idx])
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if id == "custom" && view.editor.is_none() {
                            let trigger = &view.range_focus.0[idx];
                            window.focus(trigger, cx);
                            view.start_editor(trigger.downgrade(), cx);
                        }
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
                })),
        )
    }

    fn edit_value(&mut self, dimension: Dimension, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        let hint = match dimension {
            Dimension::Since | Dimension::Until => "YYYY-MM-DD",
            Dimension::Zone => "local, UTC, America/New_York…",
            _ => self
                .prefs
                .tr("搜索或输入精确值", "Search or enter exact value"),
        };
        let value = dimension.key()(&mut editor.draft).clone();
        let label = dimension.label(self.prefs);
        let field = cx.new(|cx| Field::new(value, label, hint, first_body(), cx));
        let observe = cx.observe(&field, |_, _, cx| cx.notify());
        let focus = field.read(cx).focus.clone();
        window.focus(&focus, cx);
        editor.picker = Some(Picker {
            actions: Default::default(),
            scroll: gpui::ScrollHandle::default(),
            dimension,
            field,
            _observe: observe,
        });
        cx.notify();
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

    fn render_picker(
        p: Preferences,
        picker: &Picker,
        options: Option<&Options>,
        sky: Sky,
        cx: &Context<Self>,
    ) -> Div {
        let dimension = picker.dimension;
        let input = picker.field.read(cx).value.trim().to_owned();
        let search = input.to_lowercase();
        let choices = options.map(|o| dimension.options(o)).unwrap_or_default();
        let list = div()
            .id("values")
            .track_scroll(&picker.scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .children(
                choices
                    .iter()
                    .enumerate()
                    .filter(|(_, (key, label))| {
                        search.is_empty()
                            || key.to_lowercase().contains(&search)
                            || label.to_lowercase().contains(&search)
                    })
                    .map(|(idx, (key, label))| {
                        let value = key.clone();
                        let name = if label == key {
                            label.clone()
                        } else {
                            format!("{label} · {key}")
                        };
                        picker
                            .actions
                            .button(
                                cx,
                                ("choice", idx),
                                name,
                                first_body() + 4 + idx as isize,
                                input == *key,
                                sky,
                            )
                            .w_full()
                            .justify_start()
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.close_picker(Some(&value), window, cx)
                            }))
                    }),
            );
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(text!(dimension.label(p)))
            .child(Field::view(&picker.field, sky))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        picker
                            .actions
                            .button(
                                cx,
                                "set",
                                p.tr("使用此值", "Use value"),
                                first_body() + 1,
                                true,
                                sky,
                            )
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.close_picker(Some(&input), window, cx)
                            })),
                    )
                    .child(
                        picker
                            .actions
                            .button(
                                cx,
                                "unset",
                                p.tr("清空", "Clear"),
                                first_body() + 2,
                                false,
                                sky,
                            )
                            .on_click(cx.listener(move |view, _, window, cx| {
                                let value = if matches!(dimension, Dimension::Zone) {
                                    "local"
                                } else {
                                    ""
                                };
                                view.close_picker(Some(value), window, cx)
                            })),
                    )
                    .child(
                        picker
                            .actions
                            .button(
                                cx,
                                "go-back",
                                p.tr("返回", "Back"),
                                first_body() + 3,
                                false,
                                sky,
                            )
                            .on_click(cx.listener(|view, _, window, cx| view.dismiss(window, cx))),
                    ),
            )
            .child(list)
    }

    fn apply_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = &mut self.editor else {
            return;
        };
        if let Err(error) = editor.draft.validate() {
            editor.invalid = Some(error);
            cx.notify();
            return;
        }
        let scope = std::mem::take(&mut editor.draft);
        self.close_editor(window, cx);
        self.apply(scope, cx);
    }

    pub(super) fn filter_editor(&mut self, sky: Sky, cx: &Context<Self>) -> Div {
        let ranges = self.quick_ranges(sky, cx);
        let p = self.prefs;
        let editor = self.editor.as_mut().expect("open filter editor");
        if let Some(picker) = &editor.picker {
            let options = editor.options.as_ref().and_then(|o| o.as_ref().ok());
            return Self::render_picker(p, picker, options, sky, cx);
        }
        let mut fields = div().flex().flex_col().gap(px(8.));
        for [left, right] in [
            [Dimension::Since, Dimension::Until],
            [Dimension::Source, Dimension::Model],
            [Dimension::Host, Dimension::Project],
        ] {
            if matches!(left, Dimension::Since) && editor.draft.preset != "custom" {
                continue;
            }
            let mut pair = div().flex().gap(px(12.)).w_full();
            for dim in [left, right] {
                pair = pair.child(dimension_button(dim, editor, p, sky, cx));
            }
            fields = fields.child(pair);
        }
        fields = fields.child(dimension_button(Dimension::Zone, editor, p, sky, cx));
        let status = match editor.options.as_ref() {
            None => Some(p.tr("正在读取可选值…", "Loading choices…")),
            Some(Err(error)) => Some(error.message(p)),
            Some(Ok(_)) => None,
        };
        let invalid = editor.invalid.as_ref().map(|error| match error {
            InvalidFilter::Since | InvalidFilter::Until => p.tr(
                "请使用有效日期 YYYY-MM-DD。",
                "Use a valid date in YYYY-MM-DD format.",
            ),
            InvalidFilter::DateOrder => p.tr(
                "结束日期不能早于开始日期。",
                "The end date must not precede the start date.",
            ),
            InvalidFilter::Source => p.tr("请选择有效来源。", "Choose a valid source."),
            InvalidFilter::Timezone => p.tr(
                "请输入 IANA 时区、UTC 或 local。",
                "Enter an IANA time zone, UTC or local.",
            ),
            _ => p.tr("时间范围无效。", "Invalid time range."),
        });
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
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(16.))
                            .child(ranges)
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
                                action("apply", p.tr("应用", "Apply"), 42, true, sky)
                                    .track_focus(&editor.actions[2])
                                    .on_click(cx.listener(|view, _, window, cx| {
                                        view.apply_editor(window, cx)
                                    })),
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
        p.tr("不限", "Any")
    } else {
        editor
            .options
            .as_ref()
            .and_then(|o| o.as_ref().ok())
            .and_then(|opts| dim.options(opts).iter().find(|(key, _)| key == value))
            .map_or(value.as_str(), |(_, label)| label.as_str())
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
            .track_focus(&editor.triggers[dim as usize])
            .w_full()
            .justify_start()
            .aria_label(format!("{} · {}", dim.label(p), label))
            .bg(rgb(sky.sheet))
            .border_color(rgb(sky.secondary))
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
