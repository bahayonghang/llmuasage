use super::*;
use crate::readings::grouped;
use llmusage::query::{ActivityPayload, ToolsPayload};

mod compare;
mod suggestions;

impl Status {
    pub(super) fn label(self, p: Preferences) -> &'static str {
        match self {
            Self::Loading => p.tr("正在读取…", "Loading…"),
            Self::Observed => p.tr("已观测", "Observed"),
            Self::Empty => p.tr("暂无数据", "No data"),
            Self::NoTurns => p.tr("缺少回合记录", "No turn evidence"),
            Self::Limited => p.tr("来源证据有限", "Limited source evidence"),
            Self::TooFew => p.tr("模型不足", "Insufficient models"),
            Self::Missing => p.tr("模型无数据", "Missing model"),
            Self::LowSample => p.tr("样本较少", "Low sample"),
            Self::Failure(LoadError::Timeout) => p.tr("超时", "Timed out"),
            Self::Failure(_) => p.tr("读取失败", "Read failed"),
        }
    }
}

impl State {
    pub(super) fn panel(&self, section: Section, p: Preferences, sky: Sky, compact: bool) -> Div {
        let status = self.status(section);
        let label = status.label(p);
        let header = div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .id("behavior-status")
                    .role(Role::Status)
                    .aria_label(label)
                    .text_size(crate::theme::type_size(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(text!(label)),
            )
            .when_some(self.coverage().filter(|s| s.event_count > 0), |row, s| {
                row.child(note(
                    "coverage",
                    format!(
                        "{} · {} / {}",
                        p.tr("已计价记录", "Priced records"),
                        number(s.priced_records),
                        number(s.event_count)
                    ),
                    sky,
                ))
            });
        let body = div().flex().flex_col().gap(px(8.)).child(header);
        let explanation = match status {
            Status::Loading => return body,
            Status::Empty => Some(p.tr(
                "当前范围没有匹配的数据。",
                "No data matches this selection.",
            )),
            Status::NoTurns => Some(p.tr(
                "有用量记录，但来源未提供匹配的规范化回合。",
                "Usage exists, but no normalized turns were recorded for this selection.",
            )),
            Status::TooFew => Some(p.tr(
                "至少需要两个模型。请放宽日期或模型筛选。",
                "Comparison needs two models. Widen the date range or clear the model filter.",
            )),
            Status::Missing => Some(p.tr(
                "其中一个模型在当前范围内没有可比较的记录。",
                "One model has no comparable records in this selection.",
            )),
            _ => None,
        };
        if let Some(message) = explanation {
            return body.child(text!(message));
        }
        let table = Table {
            state: self,
            p,
            sky,
            compact,
            row_index: Default::default(),
        };
        match self.report(section) {
            Some(Report::Activity(data)) => table.activity(body, data),
            Some(Report::Tools(data)) => table.tools(body, data),
            Some(Report::Suggestions(data)) => table.suggestions(body, data),
            Some(Report::Compare(pair, inputs)) => table.compare(body, pair, *inputs),
            _ => body,
        }
    }
}

struct Table<'a> {
    state: &'a State,
    p: Preferences,
    sky: Sky,
    compact: bool,
    row_index: std::cell::Cell<usize>,
}

fn note(id: &'static str, message: impl Into<String>, sky: Sky) -> Div {
    div()
        .text_color(rgb(sky.secondary))
        .child(text!(id = id, message.into()))
}

fn number(value: i64) -> String {
    match u64::try_from(value) {
        Ok(count) => grouped(count),
        Err(_) => value.to_string(),
    }
}

fn rate(value: f64) -> String {
    format!("{:.2}%", value * 100.0)
}

fn category(key: &str, p: Preferences) -> &str {
    match key {
        "coding" => p.tr("编码", "Coding"),
        "debugging" => p.tr("调试", "Debugging"),
        "feature" => p.tr("功能设计", "Feature design"),
        "refactoring" => p.tr("重构", "Refactoring"),
        "testing" => p.tr("测试", "Testing"),
        "exploration" => p.tr("探索", "Exploration"),
        "planning" => p.tr("规划", "Planning"),
        "delegation" => p.tr("委派", "Delegation"),
        "git" => p.tr("版本控制", "Version control"),
        "build_deploy" => p.tr("构建与部署", "Build and deploy"),
        "conversation" => p.tr("对话", "Conversation"),
        "brainstorming" => p.tr("头脑风暴", "Brainstorming"),
        "general" => p.tr("未细分", "General"),
        _ => key,
    }
}

fn kind(key: &str, p: Preferences) -> &str {
    match key {
        "core" => p.tr("内置工具", "Built-in"),
        "mcp" => "MCP",
        "bash" => p.tr("命令行", "Shell"),
        "skill" => p.tr("技能", "Skill"),
        "agent" => p.tr("子代理", "Agent"),
        "planning" => p.tr("规划", "Planning"),
        "read" => p.tr("读取", "Read"),
        "edit" => p.tr("编辑", "Edit"),
        "search" => p.tr("搜索", "Search"),
        "other" => p.tr("其他", "Other"),
        _ => key,
    }
}

impl Table<'_> {
    fn row(&self, label: impl Into<String>, a: impl Into<String>, b: impl Into<String>) -> Div {
        let index = self.row_index.get();
        self.row_index.set(index + 1);
        let cell = |column: &'static str, data: String| {
            div()
                .flex_1()
                .min_w_0()
                .text_right()
                .font_family(self.sky.numbers)
                .child(text!(id = (column, index), data))
        };
        div()
            .flex()
            .gap(px(16.))
            .items_start()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(text!(id = ("label", index), label.into())),
            )
            .child(cell("left", a.into()))
            .child(cell("right", b.into()))
    }

    fn header(&self, label: &'static str, a: &'static str, b: &'static str) -> Div {
        self.row(label, a, b)
            .py(px(8.))
            .text_color(rgb(self.sky.secondary))
            .border_b_1()
            .border_color(rgb(self.sky.divider))
    }

    // Machine-generated model/tool names often contain no line breaks. Keep
    // the accessible name intact and allow full-width lines to break safely.
    fn name(&self, index: usize, name: String) -> impl IntoElement + use<> {
        let width = if self.compact { 26 } else { 36 };
        let mut run = 0;
        let mut wrapped = String::with_capacity(name.len());
        for ch in name.chars() {
            if ch.is_whitespace() {
                run = 0;
            } else {
                if run == width {
                    wrapped.push('\n');
                    run = 0;
                }
                run += 1;
            }
            wrapped.push(ch);
        }
        div()
            .id(("behavior-name", index))
            .role(Role::Group)
            .aria_label(name)
            .child(text!(wrapped))
    }

    fn activity(&self, body: Div, data: &ActivityPayload) -> Div {
        let p = self.p;
        let tools = self.state.tool_evidence();
        body.when(self.state.status(Section::Activity) == Status::Limited, |body| {
            body.child(note("activity-limit", p.tr(
                "仅显示已记录的回合。缺少工具证据时，活动可能无法细分。",
                "Only recorded turns are shown. Missing tool evidence can leave activity unclassified.",
            ), self.sky))
        })
        .child(self.header(p.tr("分类", "Category"), p.tr("回合", "Turns"), p.tr("估算费用 · USD", "Est. cost · USD")))
        .children(data.breakdown.iter().enumerate().map(|(index, r)| {
            let mut detail = format!("{} Token", number(r.total_tokens));
            if r.edit_turns > 0 {
                detail.push_str(&format!(
                    " · {} {} · {} {}",
                    p.tr("编辑", "Edits"),
                    number(r.edit_turns),
                    p.tr("一次完成率", "One-shot"),
                    rate(r.one_shot_rate),
                ));
            }
            if r.retries > 0 || (r.category != "general" && tools == Some(true)) {
                detail.push_str(&format!(" · {} {}", p.tr("重试", "Retries"), number(r.retries)));
            }
            div().id(("category", index)).child(self.row(category(&r.category, p), number(r.turns), self.state.estimate(r.estimated_cost_usd, p)))
                .child(note("details", detail, self.sky))
        }))
    }

    fn tools(&self, body: Div, data: &ToolsPayload) -> Div {
        let p = self.p;
        let body = body.when(self.state.status(Section::Tools) == Status::Limited, |body| {
            body.child(note("tools-limit", p.tr(
                "部分或全部记录没有关联的工具明细。这不代表没有调用工具。",
                "Some or all records lack linked tool details. This does not mean no tools were used.",
            ), self.sky))
        });
        body.when(self.state.tool_evidence() == Some(true), |body| {
            body.child(note("tool-attribution", p.tr("最多显示 50 组。占比按表内调用计算，同一记录的费用由关联调用分摊。", "Up to 50 groups. Shares use the calls shown; sibling calls split each record’s cost."), self.sky))
        })
        .child(self.header(p.tr("调用次数", "Calls"), p.tr("调用占比", "Call share"), p.tr("估算费用 · USD", "Est. cost · USD")))
        .children(data.breakdown.iter().enumerate().map(|(index, r)| {
            let price = self.state.estimate(r.estimated_cost_usd, p);
            if r.calls == 0 {
                return self.row(p.tr("未关联工具", "No linked tool"), p.tr("不适用", "N/A"), price);
            }
            let name = if let Some(server) = &r.mcp_server {
                format!("{} · {server} / {}", kind(&r.tool_kind, p), r.tool_name)
            } else {
                format!("{} · {}", kind(&r.tool_kind, p), r.tool_name)
            };
            div().child(self.name(index, name)).child(self.row(number(r.calls), rate(r.call_share), price))
        }))
    }
}
