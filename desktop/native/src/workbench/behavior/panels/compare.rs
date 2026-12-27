use super::*;
use llmusage::query::{CompareMetric, ModelComparePayload, ModelCompareStats};

impl Table<'_> {
    pub(super) fn compare(&self, body: Div, data: &ModelComparePayload, inputs: [bool; 2]) -> Div {
        let p = self.p;
        let (Some(a), Some(b)) = (&data.model_a, &data.model_b) else {
            return body;
        };
        let summary = |side: &ModelCompareStats| {
            if side.turns == 0 {
                p.tr("无回合证据", "No turns recorded").to_owned()
            } else if side.avg_tools_per_turn == 0.0 && side.edit_turns == 0 {
                format!("{} / {}", number(side.turns), p.tr("未知", "N/A"))
            } else {
                format!("{} / {}", number(side.turns), number(side.edit_turns))
            }
        };
        let missing = a.turns == 0
            || b.turns == 0
            || a.avg_tools_per_turn == 0.0
            || b.avg_tools_per_turn == 0.0;
        let mut body = body
            .when(data.support.level == "low_sample", |body| {
                body.child(note("sample-size", p.tr(
                    "至少一个模型不足 20 次请求或 10 个编辑回合。差异仅供参考。",
                    "At least one model has fewer than 20 calls or 10 edit turns. Treat differences as tentative.",
                ), self.sky))
            })
            .when(missing, |body| {
                body.child(note("missing", p.tr(
                    "来源未记录完整的回合或工具明细。缺少证据或分母时不显示比率。",
                    "Turn or tool evidence is limited. Ratios without evidence or a denominator are unavailable.",
                ), self.sky))
            })
            .child(self.name(0, format!("A · {}", a.model)))
            .child(self.name(1, format!("B · {}", b.model)))
            .child(self.header(p.tr("指标", "Metric"), "A", "B"))
            .child(self.row(p.tr("请求次数", "Calls"), number(a.calls), number(b.calls)))
            .child(self.row(p.tr("回合 / 编辑回合", "Turns / edits"), summary(a), summary(b)))
            .child(self.row(p.tr("Token 总量", "Total tokens"), number(a.total_tokens), number(b.total_tokens)));
        for metric in data.metrics.iter().chain(&data.working_style) {
            body = body.child(self.row(
                metric_label(metric, p),
                self.value(&metric.id, metric.model_a_value, a, inputs[0]),
                self.value(&metric.id, metric.model_b_value, b, inputs[1]),
            ));
        }
        let by_category = |edits, ratio| {
            if edits > 0 {
                format!("{} ({})", rate(ratio), number(edits))
            } else {
                p.tr("无编辑证据", "No edit evidence").into()
            }
        };
        body.when(!data.category_head_to_head.is_empty(), |body| {
            body.child(self.header(p.tr("一次完成率（编辑回合）", "One-shot (edits)"), "A", "B"))
                .children(data.category_head_to_head.iter().map(|r| {
                    self.row(
                        category(&r.category, p),
                        by_category(r.model_a_edit_turns, r.model_a_one_shot_rate),
                        by_category(r.model_b_edit_turns, r.model_b_one_shot_rate),
                    )
                }))
        })
    }

    fn value(&self, id: &str, value: f64, side: &ModelCompareStats, has_input: bool) -> String {
        let available = match id {
            "cost_per_call" => side.calls > 0,
            "cost_per_edit_turn" | "one_shot_rate" => side.edit_turns > 0,
            "cache_efficiency" => has_input,
            "tools_per_turn" | "delegation_rate" | "planning_rate" | "retry_rate" => {
                side.turns > 0 && (side.avg_tools_per_turn > 0.0 || value > 0.0)
            }
            _ => side.turns > 0,
        };
        if !available {
            return self.p.tr("不可用", "N/A").into();
        }
        match id {
            "cost_per_call" | "cost_per_edit_turn" => self.state.estimate(value, self.p),
            "tools_per_turn" => format!("{value:.2}"),
            _ => rate(value),
        }
    }
}

fn metric_label(metric: &CompareMetric, p: Preferences) -> &str {
    match metric.id.as_str() {
        "one_shot_rate" => p.tr("一次完成率", "One-shot rate"),
        "retry_rate" => p.tr("重试率", "Retry rate"),
        "cost_per_call" => p.tr("估算费用 / 请求", "Est. USD / call"),
        "cost_per_edit_turn" => p.tr("估算费用 / 编辑回合", "Est. USD / edit turn"),
        "cache_efficiency" => p.tr("缓存读取占比", "Cache efficiency"),
        "delegation_rate" => p.tr("委派率", "Delegation rate"),
        "planning_rate" => p.tr("规划率", "Planning rate"),
        "tools_per_turn" => p.tr("每回合工具调用", "Tools per turn"),
        _ => &metric.label,
    }
}
