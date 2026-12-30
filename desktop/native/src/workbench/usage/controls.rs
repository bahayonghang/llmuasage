use gpui::Entity;
use llmusage::query::{
    ExplorerDimension as Group, ExplorerGranularity as Period, ExplorerMetric as Metric,
    ExplorerTokenType as Token,
};

use super::*;
use crate::workbench::{controls::Reveal, field::Field, filters::check_slot, icon::Icon};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Setting {
    Metric,
    Group,
    Period,
    Limit,
    Session,
    Tool,
    Kind,
    Token,
}

const SETTINGS: [Setting; 8] = [
    Setting::Metric,
    Setting::Group,
    Setting::Period,
    Setting::Limit,
    Setting::Session,
    Setting::Tool,
    Setting::Kind,
    Setting::Token,
];

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Choice {
    Metric(Metric),
    Group(Group),
    Period(Period),
    Kind(Option<&'static str>),
    Token(Option<Token>),
}

impl Choice {
    pub(super) fn label(self, p: Preferences) -> &'static str {
        match self {
            Self::Metric(Metric::AttributedCostUsd) => {
                p.tr("归因费用 · USD", "Attributed cost · USD")
            }
            Self::Metric(Metric::Calls) => p.tr("调用次数", "Calls"),
            Self::Metric(Metric::Turns) => p.tr("轮次", "Turns"),
            Self::Metric(Metric::Sessions) => p.tr("会话数", "Sessions"),
            Self::Metric(Metric::TotalTokens) => p.tr("Token 总量", "Total tokens"),
            Self::Group(Group::Source) => p.tr("来源", "Source"),
            Self::Group(Group::Model) => p.tr("模型", "Model"),
            Self::Group(Group::Project) => p.tr("项目", "Project"),
            Self::Group(Group::Session) => p.tr("会话", "Session"),
            Self::Group(Group::Tool) => p.tr("工具名", "Tool name"),
            Self::Group(Group::ToolKind) => p.tr("工具类别", "Tool kind"),
            Self::Group(Group::IsTool) => p.tr("是否为工具", "Tool vs. non-tool"),
            Self::Group(Group::TokenType) => p.tr("Token 类型", "Token type"),
            Self::Period(Period::Total) => p.tr("总计", "Total"),
            Self::Period(Period::Day) => p.tr("按日", "Daily"),
            Self::Period(Period::Week) => p.tr("按周", "Weekly"),
            Self::Period(Period::Month) => p.tr("按月", "Monthly"),
            Self::Kind(None) | Self::Token(None) => p.tr("全部", "All"),
            Self::Kind(Some("(non-tool)")) => p.tr("非工具", "Non-tool"),
            Self::Kind(Some(kind)) => kind,
            Self::Token(Some(Token::Input)) => p.tr("输入", "Input"),
            Self::Token(Some(Token::CacheRead)) => p.tr("缓存读取", "Cache read"),
            Self::Token(Some(Token::CacheCreation)) => p.tr("缓存创建", "Cache creation"),
            Self::Token(Some(Token::Output)) => p.tr("输出", "Output"),
            Self::Token(Some(Token::ReasoningOutput)) => p.tr("推理输出", "Reasoning output"),
        }
    }

    fn selected(self, q: &ExplorerQuery) -> bool {
        match self {
            Self::Metric(value) => q.metric == value,
            Self::Group(value) => q.group_by == value,
            Self::Period(value) => q.granularity == value,
            Self::Kind(value) => q.filters.tool_kind.as_deref() == value,
            Self::Token(value) => q.filters.token_type == value,
        }
    }

    fn apply(self, q: &mut ExplorerQuery) {
        match self {
            Self::Metric(value) => q.metric = value,
            Self::Group(value) => q.group_by = value,
            Self::Period(value) => q.granularity = value,
            Self::Kind(value) => q.filters.tool_kind = value.map(str::to_owned),
            Self::Token(value) => q.filters.token_type = value,
        }
    }
}

impl Setting {
    fn label(self, p: Preferences) -> &'static str {
        match self {
            Self::Metric => p.tr("指标", "Metric"),
            Self::Group => p.tr("分组", "Group by"),
            Self::Period => p.tr("粒度", "Granularity"),
            Self::Limit => p.tr("排行条数", "Rank limit"),
            Self::Session => p.tr("会话 ID", "Session ID"),
            Self::Tool => p.tr("工具名", "Tool name"),
            Self::Kind => p.tr("工具类别", "Tool kind"),
            Self::Token => p.tr("Token 类型", "Token type"),
        }
    }

    fn choices(self) -> &'static [Choice] {
        match self {
            Self::Metric => &[
                Choice::Metric(Metric::AttributedCostUsd),
                Choice::Metric(Metric::Calls),
                Choice::Metric(Metric::Turns),
                Choice::Metric(Metric::Sessions),
                Choice::Metric(Metric::TotalTokens),
            ],
            Self::Group => &[
                Choice::Group(Group::Source),
                Choice::Group(Group::Model),
                Choice::Group(Group::Project),
                Choice::Group(Group::Session),
                Choice::Group(Group::Tool),
                Choice::Group(Group::ToolKind),
                Choice::Group(Group::IsTool),
                Choice::Group(Group::TokenType),
            ],
            Self::Period => &[
                Choice::Period(Period::Total),
                Choice::Period(Period::Day),
                Choice::Period(Period::Week),
                Choice::Period(Period::Month),
            ],
            Self::Kind => &[
                Choice::Kind(None),
                Choice::Kind(Some("read")),
                Choice::Kind(Some("edit")),
                Choice::Kind(Some("shell")),
                Choice::Kind(Some("mcp")),
                Choice::Kind(Some("agent")),
                Choice::Kind(Some("(non-tool)")),
            ],
            Self::Token => &[
                Choice::Token(None),
                Choice::Token(Some(Token::Input)),
                Choice::Token(Some(Token::CacheRead)),
                Choice::Token(Some(Token::CacheCreation)),
                Choice::Token(Some(Token::Output)),
                Choice::Token(Some(Token::ReasoningOutput)),
            ],
            Self::Limit | Self::Tool | Self::Session => &[],
        }
    }

    fn value(self, q: &ExplorerQuery, p: Preferences) -> String {
        match self {
            Self::Limit => q.limit.to_string(),
            Self::Session => q.filters.session_id.clone().unwrap_or_default(),
            Self::Tool => q.filters.tool_name.clone().unwrap_or_default(),
            _ => self
                .choices()
                .iter()
                .find(|c| c.selected(q))
                .expect("menu selection")
                .label(p)
                .into(),
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Metric => "usage-metric",
            Self::Group => "usage-group",
            Self::Period => "usage-period",
            Self::Limit => "usage-limit",
            Self::Session => "usage-session",
            Self::Tool => "usage-tool",
            Self::Kind => "usage-kind",
            Self::Token => "usage-token",
        }
    }

    fn order(self) -> isize {
        30 + 10 * self as isize + if (self as usize) >= 4 { 10 } else { 0 }
    }
}

pub(super) struct Picker {
    setting: Setting,
    field: Option<Entity<Field>>,
    options: Vec<FocusHandle>,
    invalid: bool,
}

fn disclosure(button: gpui::Stateful<Div>, expanded: bool, sky: Sky) -> gpui::Stateful<Div> {
    let icon = if expanded { Icon::Up } else { Icon::Down };
    button
        .pr(px(4.))
        .gap(sky.metrics.gap(4.))
        .child(icon.sized(sky.metrics.px(18.)))
}

// 常态边框与焦点色的明度相近。虚线只表示焦点，独立的内侧线在悬停时
// 出现、按下时加粗；不改变布局，也不反转高对比模式的系统文字和底色。
fn feedback(button: gpui::Stateful<Div>, sky: Sky, highlighted: bool) -> gpui::Stateful<Div> {
    let ink = if sky.high_contrast && !highlighted {
        sky.ink
    } else {
        sky.input
    };
    button
        .relative()
        .group("usage-button")
        .focus(move |s| sky.focus_outline(s).border_dashed())
        .child(
            div()
                .id("usage-pointer")
                .absolute()
                .left(px(8.))
                .right(px(8.))
                .bottom(px(2.))
                .h(px(4.))
                .border_b_2()
                .border_color(gpui::transparent_black())
                .group_hover("usage-button", move |s| s.border_color(rgb(ink)))
                .group_active("usage-button", move |s| s.bg(rgb(ink))),
        )
}

impl Workbench {
    fn open_usage_picker(&mut self, setting: Setting, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .usage
            .picker
            .as_ref()
            .is_some_and(|picker| picker.setting == setting)
        {
            self.close_usage_picker(window, cx);
            return;
        }
        let p = self.prefs;
        let q = &self.usage.query;
        let choices = setting.choices();
        let mut picker = Picker {
            setting,
            field: None,
            options: Vec::new(),
            invalid: false,
        };
        if choices.is_empty() {
            let hint = if setting == Setting::Limit {
                "1–50"
            } else {
                p.tr("输入精确值", "Enter exact value")
            };
            let field = cx.new(|cx| {
                Field::new(
                    setting.value(q, p),
                    setting.label(p),
                    hint,
                    setting.order() + 1,
                    cx,
                )
            });
            window.focus(&field.read(cx).focus.clone(), cx);
            picker.field = Some(field);
        } else {
            picker.options = (0..choices.len())
                .map(|i| {
                    cx.focus_handle()
                        .tab_index(setting.order() + 1 + i as isize)
                        .tab_stop(true)
                })
                .collect();
            let selected = choices
                .iter()
                .position(|c| c.selected(q))
                .expect("menu selection");
            window.focus(&picker.options[selected], cx);
        }
        self.usage.picker = Some(picker);
        cx.notify();
    }

    pub(super) fn close_usage_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(picker) = self.usage.picker.take() {
            window.focus(&self.usage.triggers[picker.setting as usize], cx);
            cx.notify();
        }
    }

    fn apply_usage_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = &mut self.usage.picker else {
            return;
        };
        let Some(field) = &picker.field else { return };
        let value = field.read(cx).value.trim();
        let q = &mut self.usage.query;
        let previous = picker.setting.value(q, self.prefs);
        match picker.setting {
            Setting::Limit => {
                let Some(limit) = value.parse::<usize>().ok().filter(|v| (1..=50).contains(v))
                else {
                    picker.invalid = true;
                    window.focus(&field.read(cx).focus.clone(), cx);
                    cx.notify();
                    return;
                };
                q.limit = limit;
            }
            Setting::Session => q.filters.session_id = (!value.is_empty()).then(|| value.into()),
            Setting::Tool => q.filters.tool_name = (!value.is_empty()).then(|| value.into()),
            _ => unreachable!("text field"),
        }
        let changed = previous != picker.setting.value(q, self.prefs);
        self.close_usage_picker(window, cx);
        if changed {
            self.rerun_usage(cx);
        }
    }

    fn usage_picker(&self, picker: &Picker, sky: Sky, cx: &Context<Self>) -> Div {
        let p = self.prefs;
        let setting = picker.setting;
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(sky.metrics.gap(8.))
            .p(sky.metrics.gap(12.))
            .bg(rgb(sky.rail))
            .rounded(px(8.));
        let cancel = self
            .actions
            .button(
                cx,
                "usage-close",
                p.tr("取消", "Cancel"),
                setting.order() + 9,
                false,
                sky,
            )
            .map(|el| feedback(el, sky, false))
            .on_click(cx.listener(|view, _, window, cx| view.close_usage_picker(window, cx)));
        if let Some(field) = &picker.field {
            let label = if setting == Setting::Limit {
                p.tr("排行条数 · 1–50", "Rank limit · 1–50")
            } else {
                setting.label(p)
            };
            panel = panel
                .child(text!(label))
                .child(
                    div()
                        .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                            if event.keystroke.key == "enter" {
                                view.apply_usage_field(window, cx);
                                cx.stop_propagation();
                            }
                        }))
                        .child(
                            Reveal::child(
                                div(),
                                self.reveal.targets(&field.read(cx).focus).then_some(0),
                                &self.usage.scroll,
                            )
                            .child(Field::view(field, sky)),
                        ),
                )
                .when(picker.invalid, |panel| {
                    panel.child(status(p.tr(
                        "请输入 1 至 50 的整数。",
                        "Enter a whole number from 1 to 50.",
                    )))
                })
                .child(
                    div()
                        .flex()
                        .gap(sky.metrics.gap(8.))
                        .child(
                            self.actions
                                .button(
                                    cx,
                                    "usage-apply",
                                    p.tr("应用", "Apply"),
                                    setting.order() + 2,
                                    false,
                                    sky,
                                )
                                .map(|el| feedback(el, sky, false))
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.apply_usage_field(window, cx)
                                })),
                        )
                        .when(setting != Setting::Limit, |row| {
                            row.child(
                                self.actions
                                    .button(
                                        cx,
                                        "usage-clear",
                                        p.tr("清空", "Clear"),
                                        setting.order() + 3,
                                        false,
                                        sky,
                                    )
                                    .map(|el| feedback(el, sky, false))
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        let filters = &mut view.usage.query.filters;
                                        let removed = if setting == Setting::Session {
                                            filters.session_id.take()
                                        } else {
                                            filters.tool_name.take()
                                        };
                                        view.close_usage_picker(window, cx);
                                        if removed.is_some() {
                                            view.rerun_usage(cx);
                                        }
                                    })),
                            )
                        })
                        .child(cancel),
                );
        } else {
            let options = setting
                .choices()
                .iter()
                .copied()
                .enumerate()
                .map(|(i, choice)| {
                    let selected = choice.selected(&self.usage.query);
                    action(
                        ("usage-choice", i),
                        choice.label(p),
                        setting.order() + 1 + i as isize,
                        selected,
                        sky,
                    )
                    .map(|el| feedback(el, sky, selected))
                    .accessibility_id(format!("usage-choice-{i}"))
                    .role(Role::ListBoxOption)
                    .aria_selected(selected)
                    .track_focus(&picker.options[i])
                    .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                        let Some(picker) = &view.usage.picker else {
                            return;
                        };
                        let n = picker.options.len();
                        let next = match event.keystroke.key.as_str() {
                            "left" | "up" => (i + n - 1) % n,
                            "right" | "down" => (i + 1) % n,
                            "home" => 0,
                            "end" => n - 1,
                            _ => return,
                        };
                        window.focus(&picker.options[next], cx);
                        cx.stop_propagation();
                    }))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        let changed = !choice.selected(&view.usage.query);
                        view.close_usage_picker(window, cx);
                        if changed {
                            choice.apply(&mut view.usage.query);
                            view.rerun_usage(cx);
                        }
                    }))
                });
            panel = panel
                .child(
                    Reveal::child(
                        div().flex().flex_wrap().gap(px(4.)).children(options),
                        picker
                            .options
                            .iter()
                            .position(|handle| self.reveal.targets(handle)),
                        &self.usage.scroll,
                    )
                    .id("usage-options")
                    .role(Role::ListBox)
                    .aria_label(setting.label(p)),
                )
                .child(div().flex().child(cancel));
        }
        panel
    }

    pub(super) fn usage_controls(&mut self, sky: Sky, columns: usize, cx: &Context<Self>) -> Div {
        if self.usage.triggers.is_empty() {
            self.usage.triggers = SETTINGS
                .iter()
                .map(|s| cx.focus_handle().tab_index(s.order()).tab_stop(true))
                .collect();
        }
        let p = self.prefs;
        let q = &self.usage.query;
        let mut column = div().flex().flex_col().gap(sky.metrics.gap(8.));
        let settings = if self.usage.filters_open {
            &SETTINGS[..]
        } else {
            &SETTINGS[..4]
        };
        for (i, chunk) in settings.chunks(columns).enumerate() {
            if i * columns == 4 {
                column = column.child(self.usage_toolbar(sky, cx));
            }
            let row = div()
                .flex()
                .gap(sky.metrics.gap(12.))
                .children(chunk.iter().copied().map(|setting| {
                    let value = setting.value(q, p);
                    let label = if value.is_empty() {
                        p.tr("全部", "All")
                    } else {
                        &value
                    };
                    let open = self
                        .usage
                        .picker
                        .as_ref()
                        .is_some_and(|picker| picker.setting == setting);
                    let menu = !setting.choices().is_empty();
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .child(text!(
                            id = ("usage-label", setting as usize),
                            setting.label(p)
                        ))
                        .child(
                            action(
                                ("usage-control", setting as usize),
                                label.to_owned(),
                                setting.order(),
                                false,
                                sky,
                            )
                            .map(|el| feedback(el, sky, open))
                            .track_focus(&self.usage.triggers[setting as usize])
                            .accessibility_id(setting.id())
                            .aria_label(format!("{} · {label}", setting.label(p)))
                            .aria_expanded(open)
                            .justify_between()
                            .w_full()
                            .border_color(rgb(sky.secondary))
                            .when(open, |el| {
                                el.bg(rgb(sky.input_wash)).text_color(rgb(sky.input))
                            })
                            .when(menu, |el| disclosure(el, open, sky))
                            .on_key_down(cx.listener(
                                move |view, event: &KeyDownEvent, window, cx| {
                                    if event.keystroke.key == "down" && !open {
                                        view.open_usage_picker(setting, window, cx);
                                        cx.stop_propagation();
                                    }
                                },
                            ))
                            .on_click(cx.listener(
                                move |view, _, window, cx| {
                                    view.open_usage_picker(setting, window, cx)
                                },
                            )),
                        )
                }));
            let focused = chunk
                .iter()
                .position(|s| self.reveal.targets(&self.usage.triggers[*s as usize]));
            column = column.child(Reveal::child(row, focused, &self.usage.scroll));
            if let Some(picker) = &self.usage.picker
                && chunk.contains(&picker.setting)
            {
                column = column.child(self.usage_picker(picker, sky, cx));
            }
        }
        if !self.usage.filters_open {
            return column.child(self.usage_toolbar(sky, cx));
        }
        let include = self.usage.query.filters.is_tool.is_none();
        let non_tool = self.actions.focus("usage-non-tool", 120, cx);
        let clear = self.actions.focus("usage-clear-local", 121, cx);
        let row = div()
            .flex()
            .flex_wrap()
            .gap(sky.metrics.gap(8.))
            .child(
                self.usage_toggle(
                    "usage-non-tool",
                    p.tr("包含非工具项", "Include non-tool"),
                    120,
                    include,
                    sky,
                    cx,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.close_usage_picker(window, cx);
                    view.usage.query.filters.is_tool = include.then_some(true);
                    window.focus(&view.actions.focus("usage-non-tool", 120, cx), cx);
                    view.rerun_usage(cx);
                })),
            )
            .child(
                self.actions
                    .button(
                        cx,
                        "usage-clear-local",
                        p.tr("清除本页筛选", "Clear page filters"),
                        121,
                        false,
                        sky,
                    )
                    .map(|el| feedback(el, sky, false))
                    .accessibility_id("usage-clear-local")
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.close_usage_picker(window, cx);
                        window.focus(&view.actions.focus("usage-filters", 71, cx), cx);
                        if view.usage.filter_count() != 0 {
                            view.usage.query.filters = Default::default();
                            view.rerun_usage(cx);
                        }
                    })),
            );
        let focus = [non_tool, clear]
            .iter()
            .position(|f| self.reveal.targets(f));
        column.child(Reveal::child(row, focus, &self.usage.scroll))
    }

    fn usage_toggle(
        &self,
        id: &'static str,
        label: &'static str,
        order: isize,
        active: bool,
        sky: Sky,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let p = self.prefs;
        let state = if active {
            p.tr("开", "On")
        } else {
            p.tr("关", "Off")
        };
        self.actions
            .button(cx, id, label, order, active, sky)
            .pl(px(4.))
            // 关闭时保留首格和字重，避免后续按钮横移或在窄窗中换行。
            .when(!active, |el| {
                el.font_weight(gpui::FontWeight::SEMIBOLD)
                    .flex_row_reverse()
                    .child(check_slot(sky, false))
            })
            .map(|el| feedback(el, sky, active))
            .accessibility_id(id)
            .aria_toggled(active.into())
            .aria_label(format!("{label} · {state}"))
            .border_color(rgb(sky.secondary))
    }

    fn usage_toolbar(&self, sky: Sky, cx: &Context<Self>) -> Div {
        let p = self.prefs;
        let other = self.usage.query.include_other;
        let count = self.usage.filter_count();
        let label = format!("{} · {count}", p.tr("本页筛选", "Page filters"));
        let expanded = self.usage.filters_open;
        let row = div()
            .flex()
            .flex_wrap()
            .gap(sky.metrics.gap(8.))
            .child(
                self.usage_toggle(
                    "usage-other",
                    p.tr("包含其他", "Include Other"),
                    70,
                    other,
                    sky,
                    cx,
                )
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.close_usage_picker(window, cx);
                    window.focus(&view.actions.focus("usage-other", 70, cx), cx);
                    view.usage.query.include_other = !other;
                    view.rerun_usage(cx);
                })),
            )
            .child(
                self.actions
                    .button(cx, "usage-filters", label, 71, false, sky)
                    .map(|el| feedback(el, sky, false))
                    .accessibility_id("usage-filters")
                    .aria_expanded(expanded)
                    .map(|el| disclosure(el, expanded, sky))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.close_usage_picker(window, cx);
                        view.usage.filters_open = !expanded;
                        window.focus(&view.actions.focus("usage-filters", 71, cx), cx);
                        cx.notify();
                    })),
            )
            .child(
                self.actions
                    .button(
                        cx,
                        "usage-reset",
                        p.tr("重置分析", "Reset analysis"),
                        72,
                        false,
                        sky,
                    )
                    .map(|el| feedback(el, sky, false))
                    .accessibility_id("usage-reset")
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.close_usage_picker(window, cx);
                        window.focus(&view.usage.triggers[0], cx);
                        view.usage.filters_open = false;
                        let defaults = ExplorerQuery::default();
                        let query = &view.usage.query;
                        if view.usage.filter_count() != 0
                            || query.metric != defaults.metric
                            || query.group_by != defaults.group_by
                            || query.granularity != defaults.granularity
                            || query.limit != defaults.limit
                            || !query.include_other
                        {
                            view.usage.query = defaults;
                            view.rerun_usage(cx);
                        }
                        cx.notify();
                    })),
            );
        let focus = ["usage-other", "usage-filters", "usage-reset"]
            .iter()
            .enumerate()
            .position(|(i, id)| {
                self.reveal
                    .targets(&self.actions.focus(*id, 70 + i as isize, cx))
            });
        Reveal::child(row, focus, &self.usage.scroll)
    }
}

impl State {
    fn filter_count(&self) -> usize {
        let f = &self.query.filters;
        [
            f.session_id.is_some(),
            f.tool_name.is_some(),
            f.tool_kind.is_some(),
            f.is_tool.is_some(),
            f.token_type.is_some(),
        ]
        .into_iter()
        .filter(|active| *active)
        .count()
    }
}
