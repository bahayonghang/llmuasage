use super::*;
use llmusage::query::{OptimizeFinding, OptimizePayload};

impl Table<'_> {
    pub(super) fn suggestions(&self, body: Div, data: &OptimizePayload) -> Div {
        let p = self.p;
        let body = body.child(note(
            "read-only",
            p.tr(
                "只读分析。估算节省量可能重叠，不会清理或改写文件。",
                "Read-only. Estimates can overlap. No files are cleaned up or changed.",
            ),
            self.sky,
        ));
        let tools = self.state.tool_evidence();
        let body = body.when(tools != Some(true), |body| {
            body.child(note(
                "tool-evidence",
                p.tr(
                    "工具证据不足，无法据此判断工具使用效率。",
                    "There is not enough tool evidence to judge tool use.",
                ),
                self.sky,
            ))
        });
        // No detectors firing on turn-only sources does not imply a perfect
        // score or measured zero potential savings. Keep real turn findings.
        let body = body.when(tools == Some(true) || !data.findings.is_empty(), |body| {
            body.child(self.header(
                p.tr("评分", "Score"),
                p.tr("预计节省 Token", "Potential tokens saved"),
                p.tr("预计节省费用", "Potential USD saved"),
            ))
            .child(self.row(
                format!("{} · {} / 100", data.grade, data.score),
                number(data.estimated_savings_tokens),
                self.state.estimate(data.estimated_savings_usd, p),
            ))
        });
        if data.findings.is_empty() {
            return body.child(text!(p.tr(
                "已记录的行为未触发优化建议。",
                "No suggestions were triggered by the recorded behavior."
            )));
        }
        body.children(data.findings.iter().enumerate().map(|(i, finding)| {
            let (title, evidence, tip) = finding_copy(finding, p);
            let severity = match finding.severity.as_str() {
                "high" => p.tr("高", "High"),
                "medium" => p.tr("中", "Medium"),
                _ => p.tr("低", "Low"),
            };
            div()
                .id(("finding", i))
                .flex()
                .flex_col()
                .gap(px(4.))
                .pt(px(8.))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(text!(format!("{title} · {severity}"))),
                )
                .child(self.name(i, evidence))
                .child(text!(tip.to_owned()))
                .child(note(
                    "savings",
                    format!(
                        "{} · {} Token · {}",
                        p.tr("预计节省", "Potential savings"),
                        number(finding.estimated_savings_tokens),
                        self.state.estimate(finding.estimated_savings_usd, p)
                    ),
                    self.sky,
                ))
        }))
    }
}

// The public Dashboard returns canonical English evidence, not detector
// parameters. Translate only its fixed prose, preserving identifiers verbatim.
fn finding_copy(f: &OptimizeFinding, p: Preferences) -> (&str, String, &str) {
    if p.english {
        return (&f.title, f.evidence.clone(), &f.recommendation);
    }
    let e = f.evidence.as_str();
    match f.id.as_str() {
        "low_read_edit_ratio" => (
            "读取和编辑调用比例偏低",
            e.strip_suffix(" edit calls in this filter.")
                .and_then(|s| s.split_once(" read/search calls for "))
                .map_or_else(|| "读取和搜索次数相对较少。".into(), |(reads, edits)| format!("读取或搜索 {reads} 次，编辑 {edits} 次。")),
            "大范围编辑前，先查看相关文件。",
        ),
        "duplicate_reads" => (
            "同一会话重复读取",
            e.strip_prefix("Session ")
                .and_then(|s| s.strip_suffix(" times."))
                .and_then(|s| s.rsplit_once("` "))
                .and_then(|(s, calls)| Some((s.split_once(" read/search target `")?, calls)))
                .map_or_else(|| "同一目标被多次读取或搜索。".into(), |((session, target), calls)| format!("会话 {session} 读取或搜索 {target} 共 {calls} 次。")),
            "记录关键事实，或缩小再次读取的范围。",
        ),
        "junk_reads" => (
            "读取了生成文件或依赖项",
            e.strip_suffix("`.")
                .and_then(|s| s.split_once(" read/search calls touched generated or dependency-looking paths; example `"))
                .map_or_else(|| "读取或搜索了疑似生成目录或依赖目录。".into(), |(calls, example)| format!("读取或搜索了 {calls} 次，例如 {example}。")),
            "手动排查时优先查看源码目录，跳过生成目录和依赖目录。",
        ),
        "session_outlier" => (
            "单个会话占比较高",
            e.strip_prefix("Session ")
                .and_then(|s| s.strip_suffix(" of turn tokens in this filter."))
                .and_then(|s| s.rsplit_once(" accounts for "))
                .map_or_else(|| "回合 Token 集中在一个会话中。".into(), |(session, share)| format!("会话 {session} 占当前回合 Token 的 {share}。")),
            "先检查这个会话是否存在长上下文或重复重试，再考虑全局调整。",
        ),
        _ => (&f.title, f.evidence.clone(), &f.recommendation),
    }
}
