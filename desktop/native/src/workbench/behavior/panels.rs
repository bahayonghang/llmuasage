use super::*;
use crate::readings::grouped;
use llmusage::query::{ActivityPayload, ToolsPayload};

mod compare;
mod suggestions;

impl Status {
    pub(super) fn label(self, p: Preferences) -> &'static str {
        match self {
            Self::Loading => p.tr("正在读取…", "Loading…"),
            Self::PendingTools => p.tr("工具明细读取中", "Reading tool details"),
            Self::ToolCoverageUnknown => p.tr("工具覆盖未知", "Tool coverage unknown"),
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
    pub(super) fn legend(&self, section: Section, p: Preferences, sky: Sky) -> Div {
        let status = self.status(section);
        let label = status.label(p);
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(sky.metrics.gap(8.))
            .child(
                div()
                    .id("behavior-status")
                    .accessibility_id("behavior-status")
                    .role(Role::Status)
                    .aria_label(label)
                    .text_size(crate::theme::type_size(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(text!(label)),
            )
            .when(self.version.is_some(), |row| {
                row.child(note(
                    "edition",
                    format!("{} {}", p.tr("数据版本", "Report version"), self.edition),
                    sky,
                ))
            })
            .when(self.status(Section::Coverage) == Status::Loading, |row| {
                let label = p.tr("计价覆盖读取中", "Reading pricing coverage");
                row.child(
                    div()
                        .id("behavior-coverage-loading")
                        .accessibility_id("behavior-coverage-loading")
                        .role(Role::Status)
                        .aria_label(label)
                        .text_color(rgb(sky.secondary))
                        .child(text!(label)),
                )
            })
            .when_some(self.coverage(), |row, s| {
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
            })
    }

    pub(super) fn panel(&self, section: Section, p: Preferences, sky: Sky, compact: bool) -> Div {
        let status = self.status(section);
        let body = div().flex().flex_col().gap(sky.metrics.gap(8.));
        let explanation = match status {
            Status::Loading => return body,
            Status::Empty => Some(p.tr(
                "当前范围没有匹配的数据。",
                "No data matches this selection.",
            )),
            Status::NoTurns => Some(p.tr(
                "当前范围缺少规范化回合，无法分析活动或提出建议。",
                "No normalized turns are available for activity or suggestions in this selection.",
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
            return body.child(text!(id = "explanation", message));
        }
        let body = if matches!(section, Section::Activity | Section::Suggestions) {
            match self.status(Section::Tools) {
                Status::Failure(_) => body.child(note("tool-failure", p.tr(
                    "工具明细读取失败，仍可查看已记录的回合。请在工具使用中重试。",
                    "Tool details failed to load. Recorded turns are available. Retry in Tools.",
                ), sky)),
                Status::Limited | Status::Empty => body.child(note("tool-limit", p.tr(
                    "部分记录缺少工具明细，分类和建议仅反映已有证据。",
                    "Some records lack tool details. Categories and suggestions use only recorded evidence.",
                ), sky)),
                _ => body,
            }
        } else {
            body
        };
        let body = body.when(
            matches!(section, Section::Tools | Section::Activity | Section::Suggestions)
                && self.status(Section::Tools) == Status::ToolCoverageUnknown,
            |body| {
                let message = if p.english {
                    format!("The table reached {TOOL_GROUP_LIMIT} groups. Records without linked tools may be outside the table.")
                } else {
                    format!("工具表已达 {TOOL_GROUP_LIMIT} 组上限，未关联工具的记录可能未列出。")
                };
                body.child(note("tool-coverage", message, sky))
            },
        );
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
            .gap(self.sky.metrics.gap(16.))
            .items_start()
            .when(self.compact, |row| row.gap(self.sky.metrics.gap(8.)))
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
            .py(self.sky.metrics.gap(8.))
            .text_color(rgb(self.sky.secondary))
            .border_b_1()
            .border_color(rgb(self.sky.divider))
    }

    // GPUI wraps even long unbroken runs at shaped glyph boundaries.
    fn name(&self, index: usize, name: String) -> impl IntoElement + use<> {
        div()
            .id(("behavior-name", index))
            .role(Role::Group)
            .aria_label(name.clone())
            .min_w_0()
            .w_full()
            .whitespace_normal()
            .child(text!(name))
    }

    fn activity(&self, body: Div, data: &ActivityPayload) -> Div {
        let p = self.p;
        let turn_count: u64 = data.breakdown.iter().map(|r| r.turns as u64).sum();
        let call_count: u64 = data.breakdown.iter().map(|r| r.call_count as u64).sum();
        let turns = number(turn_count as i64);
        let calls = number(call_count as i64);
        let sample = if p.english {
            format!(
                "{turns} {} · {calls} {}",
                p.unit(turn_count, "个回合", "turn", "turns"),
                p.unit(call_count, "次请求", "call", "calls")
            )
        } else {
            format!("{turns} 个回合 · {calls} 次请求")
        };
        body.child(note("activity-sample", sample, self.sky))
            .when(
                data.breakdown.iter().any(|r| r.category == "general"),
                |body| {
                    body.child(note(
                        "activity-limit",
                        p.tr(
                            "未细分的回合缺少足够的分类依据。",
                            "General turns lack enough detail for a specific category.",
                        ),
                        self.sky,
                    ))
                },
            )
            .child(self.header(
                p.tr("分类", "Category"),
                p.tr("回合", "Turns"),
                p.tr("估算费用 · USD", "Est. cost · USD"),
            ))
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
                if r.retries > 0
                    || (r.category != "general"
                        && self.state.status(Section::Tools) == Status::Observed)
                {
                    detail.push_str(&format!(
                        " · {} {}",
                        p.tr("重试", "Retries"),
                        number(r.retries)
                    ));
                }
                div()
                    .id(("category", index))
                    .child(self.row(
                        category(&r.category, p),
                        number(r.turns),
                        self.state.estimate(r.estimated_cost_usd, p),
                    ))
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
        let call_count: u64 = data.breakdown.iter().map(|r| r.calls as u64).sum();
        let calls = number(call_count as i64);
        body.when(data.breakdown.iter().any(|r| r.calls > 0), |body| {
            let sample = if p.english {
                format!(
                    "{calls} {} shown across up to {TOOL_GROUP_LIMIT} groups. Shares use calls shown. Sibling calls split the record’s cost.",
                    p.unit(call_count, "次关联调用", "linked call", "linked calls")
                )
            } else {
                format!("表内共 {calls} 次关联调用，最多显示 {TOOL_GROUP_LIMIT} 组。占比按表内调用计算，同一记录的费用由关联调用分摊。")
            };
            body.child(note("tool-attribution", sample, self.sky))
        })
        .child(self.header(p.tr("调用次数", "Calls"), p.tr("调用占比", "Call share"), p.tr("估算费用 · USD", "Est. cost · USD")))
        .children(data.breakdown.iter().enumerate().map(|(index, r)| {
            let price = self.state.estimate(r.estimated_cost_usd, p);
            if r.calls == 0 {
                return self.row(p.tr("未关联工具", "No linked tool"), p.tr("不适用", "N/A"), price).id(("tool", index));
            }
            let name = if let Some(server) = &r.mcp_server {
                format!("{} · {server} / {}", kind(&r.tool_kind, p), r.tool_name)
            } else {
                format!("{} · {}", kind(&r.tool_kind, p), r.tool_name)
            };
            div()
                .id(("tool", index))
                .flex().flex_col().gap(self.sky.metrics.gap(4.))
                .child(self.name(index, name))
                .child(self.row(number(r.calls), rate(r.call_share), price))
        }))
    }
}
