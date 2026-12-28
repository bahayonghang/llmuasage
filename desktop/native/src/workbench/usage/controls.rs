use gpui::Entity;
use llmusage::query::{
    ExplorerDimension as Group, ExplorerGranularity as Period, ExplorerMetric as Metric,
    ExplorerTokenType as Token,
};

use super::*;
use crate::workbench::field::Field;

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

    fn order(self) -> isize {
        30 + 10 * self as isize
    }
}

pub(super) struct Picker {
    setting: Setting,
    field: Option<Entity<Field>>,
    options: Vec<FocusHandle>,
    invalid: bool,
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
        self.close_usage_picker(window, cx);
        self.rerun_usage(cx);
    }

    fn usage_picker(&self, picker: &Picker, sky: Sky, cx: &Context<Self>) -> Div {
        let p = self.prefs;
        let setting = picker.setting;
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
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
                        .child(Field::view(field, sky)),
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
                        .gap(px(8.))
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
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        if setting == Setting::Session {
                                            view.usage.query.filters.session_id = None;
                                        } else {
                                            view.usage.query.filters.tool_name = None;
                                        }
                                        view.close_usage_picker(window, cx);
                                        view.rerun_usage(cx);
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
                        choice.apply(&mut view.usage.query);
                        view.close_usage_picker(window, cx);
                        view.rerun_usage(cx);
                    }))
                });
            panel = panel
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(4.))
                        .id("usage-options")
                        .role(Role::ListBox)
                        .aria_label(setting.label(p))
                        .children(options),
                )
                .child(div().flex().child(cancel));
        }
        panel
    }

    pub(super) fn usage_controls(&mut self, sky: Sky, narrow: bool, cx: &Context<Self>) -> Div {
        if self.usage.triggers.is_empty() {
            self.usage.triggers = SETTINGS
                .iter()
                .map(|s| cx.focus_handle().tab_index(s.order()).tab_stop(true))
                .collect();
        }
        let p = self.prefs;
        let q = &self.usage.query;
        let mut column = div().flex().flex_col().gap(px(8.));
        for chunk in SETTINGS.chunks(if narrow { 2 } else { 4 }) {
            let row = div()
                .flex()
                .gap(px(12.))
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
                            .track_focus(&self.usage.triggers[setting as usize])
                            .aria_label(format!("{} · {label}", setting.label(p)))
                            .aria_expanded(open)
                            .justify_between()
                            .w_full()
                            .border_color(rgb(sky.secondary))
                            .when(open, |el| {
                                el.bg(rgb(sky.input_wash)).text_color(rgb(sky.input))
                            })
                            .when(menu, |el| el.child(if open { "▴" } else { "▾" }))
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
            column = column.child(row);
            if let Some(picker) = &self.usage.picker
                && chunk.contains(&picker.setting)
            {
                column = column.child(self.usage_picker(picker, sky, cx));
            }
        }
        let toggles = [
            (p.tr("包含其他", "Include Other"), q.include_other),
            (
                p.tr("包含非工具项", "Include non-tool"),
                q.filters.is_tool.is_none(),
            ),
        ];
        column.child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .children(toggles.into_iter().enumerate().map(|(i, (label, active))| {
                    self.actions
                        .button(
                            cx,
                            ("usage-toggle", i),
                            label,
                            110 + i as isize,
                            active,
                            sky,
                        )
                        .aria_label(format!(
                            "{label} · {}",
                            if active {
                                p.tr("开", "On")
                            } else {
                                p.tr("关", "Off")
                            }
                        ))
                        .border_color(rgb(sky.secondary))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.close_usage_picker(window, cx);
                            if i == 0 {
                                view.usage.query.include_other = !active;
                            } else {
                                view.usage.query.filters.is_tool = active.then_some(true);
                            }
                            view.rerun_usage(cx);
                        }))
                }))
                .child(
                    self.actions
                        .button(
                            cx,
                            "usage-reset",
                            p.tr("重置分析", "Reset analysis"),
                            112,
                            false,
                            sky,
                        )
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.close_usage_picker(window, cx);
                            view.usage.query = ExplorerQuery::default();
                            view.rerun_usage(cx);
                        })),
                ),
        )
    }
}
