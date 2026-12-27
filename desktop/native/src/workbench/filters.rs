use std::sync::Arc;

use gpui::{
    Context, Div, Entity, FontWeight, Role, SharedString, Subscription, Window, div, prelude::*,
    px, rgb, text,
};

use super::{Control, Workbench, field::Field};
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
    dimension: Dimension,
    field: Entity<Field>,
    _observe: Subscription,
}

pub(super) struct Editor {
    draft: Scope,
    cadence: u64,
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
        .h(px(44.))
        .min_w(px(44.))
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
        .hover(move |s| s.bg(rgb(sky.input_wash)).text_color(rgb(sky.input)))
        .focus(move |s| s.border_color(rgb(sky.focus)))
        .child(div().min_w_0().truncate().child(label))
}

impl Workbench {
    pub(super) fn open_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let loading = Arc::new(Cancel::default());
        self.editor = Some(Editor {
            draft: self.scope.clone(),
            cadence: self.auto_refresh_ms,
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
        window.focus(&self.focus[Control::Filters as usize], cx);
        cx.notify();
    }

    pub(super) fn close_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor = None;
        window.focus(&self.focus[Control::Filters as usize], cx);
        cx.notify();
    }

    pub(super) fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.editor {
            if editor.picker.take().is_none() {
                self.close_editor(window, cx);
            } else {
                window.focus(&self.focus[Control::Filters as usize], cx);
                cx.notify();
            }
        } else {
            cx.propagate();
        }
    }

    pub(super) fn quick_ranges(&self, sky: Sky, cx: &Context<Self>) -> Div {
        let p = self.prefs;
        let selected = self.editor.as_ref().map_or(&self.scope, |e| &e.draft);
        div()
            .flex()
            .flex_wrap()
            .flex_shrink_0()
            .items_center()
            .gap(px(4.))
            .children(PERIODS.into_iter().enumerate().map(|(idx, (id, zh, en))| {
                action(
                    id,
                    p.tr(zh, en),
                    10 + idx as isize,
                    id == selected.preset,
                    sky,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    if id == "custom" && view.editor.is_none() {
                        view.open_editor(window, cx);
                    }
                    if let Some(editor) = &mut view.editor {
                        editor.draft.select(id);
                        editor.invalid = None;
                        cx.notify();
                    } else if view.scope.preset != id {
                        let mut scope = view.scope.clone();
                        scope.select(id);
                        view.apply(scope, view.auto_refresh_ms, cx);
                    }
                }))
            }))
    }

    fn edit_value(
        &mut self,
        dimension: Dimension,
        sky: Sky,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        let field = cx.new(|cx| Field::new(value, dimension.label(self.prefs), hint, sky, cx));
        let observe = cx.observe(&field, |_, _, cx| cx.notify());
        let focus = field.read(cx).focus.clone();
        window.focus(&focus, cx);
        editor.picker = Some(Picker {
            dimension,
            field,
            _observe: observe,
        });
        cx.notify();
    }

    fn choose(&mut self, value: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.editor
            && let Some(picker) = editor.picker.take()
        {
            *picker.dimension.key()(&mut editor.draft) = value.to_owned();
            editor.invalid = None;
            window.focus(&self.focus[Control::Filters as usize], cx);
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
                        action(("choice", idx), name, 20 + idx as isize, input == *key, sky)
                            .w_full()
                            .justify_start()
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.choose(&value, window, cx)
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
            .child(picker.field.clone())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        action("set", p.tr("使用此值", "Use value"), 11, true, sky).on_click(
                            cx.listener(move |view, _, window, cx| view.choose(&input, window, cx)),
                        ),
                    )
                    .child(
                        action("unset", p.tr("清空", "Clear"), 12, false, sky).on_click(
                            cx.listener(move |view, _, window, cx| {
                                view.choose(
                                    if matches!(dimension, Dimension::Zone) {
                                        "local"
                                    } else {
                                        ""
                                    },
                                    window,
                                    cx,
                                )
                            }),
                        ),
                    )
                    .child(
                        action("go-back", p.tr("返回", "Back"), 13, false, sky)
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
        let cadence = editor.cadence;
        self.close_editor(window, cx);
        self.apply(scope, cadence, cx);
    }

    pub(super) fn filter_editor(&mut self, sky: Sky, cx: &Context<Self>) -> Div {
        let ranges = self.quick_ranges(sky, cx);
        let p = self.prefs;
        let editor = self.editor.as_mut().expect("open filter editor");
        let options = editor.options.as_ref().and_then(|o| o.as_ref().ok());
        if let Some(picker) = &editor.picker {
            return Self::render_picker(p, picker, options, sky, cx);
        }
        let mut fields = div().flex().flex_col().gap(px(8.));
        let mut row = 0;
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
                pair = pair.child(dimension_button(
                    dim,
                    &mut editor.draft,
                    options,
                    p,
                    sky,
                    20 + row,
                    cx,
                ));
                row += 1;
            }
            fields = fields.child(pair);
        }
        let auto = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(4.))
            .child(text!(p.tr("自动刷新", "Auto-refresh")))
            .child(
                div().flex().gap(px(4.)).children(
                    [(0, p.tr("关", "Off")), (30_000, "30 s"), (60_000, "60 s")]
                        .into_iter()
                        .enumerate()
                        .map(|(ix, (period, label))| {
                            action(
                                ("interval", ix),
                                label,
                                31 + ix as isize,
                                editor.cadence == period,
                                sky,
                            )
                            .on_click(cx.listener(
                                move |view, _, _, cx| {
                                    if let Some(editor) = &mut view.editor {
                                        editor.cadence = period;
                                        cx.notify();
                                    }
                                },
                            ))
                        }),
                ),
            );
        fields = fields.child(
            div()
                .flex()
                .gap(px(12.))
                .w_full()
                .child(dimension_button(
                    Dimension::Zone,
                    &mut editor.draft,
                    None,
                    p,
                    sky,
                    30,
                    cx,
                ))
                .child(auto),
        );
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
                                action("cancel", p.tr("取消", "Cancel"), 41, false, sky).on_click(
                                    cx.listener(|view, _, window, cx| {
                                        view.close_editor(window, cx)
                                    }),
                                ),
                            )
                            .child(
                                action("apply", p.tr("应用", "Apply"), 42, true, sky).on_click(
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
    scope: &mut Scope,
    options: Option<&Options>,
    p: Preferences,
    sky: Sky,
    index: isize,
    cx: &Context<Workbench>,
) -> Div {
    let value = dim.key()(scope);
    let label = if value.is_empty() {
        p.tr("不限", "Any")
    } else {
        options
            .and_then(|opts| dim.options(opts).iter().find(|(key, _)| key == value))
            .map_or(value.as_str(), |(_, label)| label.as_str())
    };
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .flex_col()
        .gap(px(4.))
        .child(text!(dim.label(p)))
        .child(
            action(
                ("dimension", index as usize),
                label.to_owned(),
                index,
                false,
                sky,
            )
            .w_full()
            .justify_start()
            .aria_label(format!("{} · {}", dim.label(p), label))
            .bg(rgb(sky.sheet))
            .border_color(rgb(sky.secondary))
            .on_click(
                cx.listener(move |view, _, window, cx| view.edit_value(dim, sky, window, cx)),
            ),
        )
}
