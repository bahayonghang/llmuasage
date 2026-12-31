use gpui::{Context, Div, FontWeight, div, prelude::*, px, rgb, text};
use llmusage::SourceKind;

use super::{Preferences, Report, Section, Sky, Workbench};
use crate::{
    model::status::{Detail, PAGE_SIZE, Row, Run},
    readings::{cost, grouped},
};

fn heading(label: &'static str) -> Div {
    div()
        .text_size(crate::theme::type_size(16.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text!(id = label, label))
}

fn metadata(value: String, sky: Sky) -> Div {
    div().text_color(rgb(sky.secondary)).child(text!(value))
}

fn source(id: &str) -> &'static str {
    SourceKind::parse_id(id).map_or("?", SourceKind::as_str)
}

fn run_label(run: &Run, p: Preferences) -> String {
    let state = match run.status {
        // A completed engine run may include skipped or failed sources.
        "success" => p.tr("已结束", "Finished"),
        "failed" => p.tr("失败", "Failed"),
        "running" => p.tr("运行中", "Running"),
        "cancelled" => p.tr("已取消", "Cancelled"),
        "aborted" => p.tr("中断", "Interrupted"),
        _ => p.tr("未知", "Unknown"),
    };
    format!("{state} · {} · {}", run.command, run.at)
}

fn row_detail(row: &Row, p: Preferences) -> String {
    let tr = |zh, en| p.tr(zh, en);
    let last = |time: &Option<String>| {
        time.as_ref()
            .map(|s| format!("{} {s}", tr("最近记录", "Latest")))
            .unwrap_or_default()
    };
    match &row.detail {
        Detail::Trend => String::new(),
        Detail::Source(at) => last(at),
        Detail::Host { key, latest } => format!("{key}  {}", last(latest)),
        Detail::Project { key, reference } => reference
            .as_ref()
            .map_or_else(|| key.clone(), |r| format!("{r} · {key}")),
        Detail::Cost { priced, usd } => format!(
            "{} · {} {priced}/{}",
            cost(
                *usd,
                *priced as u64,
                row.events.unwrap_or_default() as u64,
                p.english
            ),
            tr("已计价", "Priced"),
            row.events.unwrap_or_default()
        ),
        Detail::Model {
            input,
            output,
            cache_read,
            cache_write,
            reasoning,
            pricing,
            priced,
            usd,
        } => {
            let amount = cost(
                *usd,
                *priced as u64,
                row.events.unwrap_or_default() as u64,
                p.english,
            );
            let price = match pricing.as_str() {
                "unpriced" => amount,
                "mixed" => format!("{} · {amount}", tr("混合计价", "Mixed pricing")),
                status => format!("{amount} · {status}"),
            };
            format!(
                "{} {input} · {} {output} · {} {cache_read} / {cache_write} · {} {reasoning} · {price}",
                tr("输入", "Input"),
                tr("输出", "Output"),
                tr("缓存读 / 写", "Cache read / write"),
                tr("推理", "Reasoning")
            )
        }
    }
}

impl Workbench {
    pub(super) fn status_detail(
        &self,
        report: &Report,
        sky: Sky,
        compact: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.prefs;
        let tr = |zh, en| p.tr(zh, en);
        let section = self.status.section;
        let mut body = div().flex().flex_col().gap(px(12.));
        if section == Section::Sync {
            let lock = if let Some(holder) = &report.holder {
                format!("{} · {holder}", tr("工作锁已占用", "Worker lock held"))
            } else {
                tr("工作锁可用", "Worker lock available").to_owned()
            };
            if !self.syncing() {
                body = body.child(text!(lock));
            }
            let Some(center) = &report.center else {
                return body
                    .child(text!(tr(
                        "工作锁释放后可重新读取明细。",
                        "Reload details when the worker releases its lock."
                    )))
                    .child(
                        self.actions
                            .button(
                                cx,
                                "status-lock-retry",
                                tr("重新读取", "Reload"),
                                42,
                                false,
                                sky,
                            )
                            .on_click(cx.listener(|view, _, _, cx| view.load_status(true, cx))),
                    );
            };
            let last = center
                .last
                .as_ref()
                .map(|r| run_label(r, p))
                .unwrap_or_else(|| tr("尚无同步记录", "No sync recorded").into());
            body = body.child(text!(format!("{} · {last}", tr("最近一次", "Latest run"))));
            let failed = center.last.as_ref().is_some_and(|r| r.status == "failed");
            let previous_issues = center.sources.iter().any(|s| s.error_key.is_some());
            if failed || previous_issues || !center.legacy.is_empty() {
                body = body.child(heading(tr("需要处理", "Needs attention")));
            }
            if failed {
                body = body.child(text!(tr(
                    "上次同步失败。查看诊断，排除问题后重新同步。",
                    "The last sync failed. Check Diagnostics, resolve the issue and retry."
                )));
            }
            if previous_issues {
                body = body.child(text!(tr(
                    "上次同步发现来源问题。检查文件诊断、来源目录和读取权限后重试。",
                    "The last source sync reported issues. Check file diagnostics, folders and read permissions before retrying."
                )));
            }
            if !center.legacy.is_empty() {
                body = body.child(text!(format!(
                    "{} · {}",
                    tr(
                        "普通同步跳过旧口径来源并保留历史。修复前先核对文件诊断",
                        "Ordinary sync skips legacy sources and keeps history. Check file diagnostics before repair"
                    ),
                    center.legacy.join(", ")
                )));
            }
            let m = &center.metrics;
            body = body.child(heading(tr("来源状态", "Source status")));
            if center.sources.is_empty() {
                return body.child(metadata(
                    tr("尚无来源同步结果。", "No source results yet.").into(),
                    sky,
                ));
            }
            body = body.child(metadata(
                format!(
                    "{} {} · {} {} · {} {} · {} {}",
                    tr("来源", "Sources"),
                    m.sources_total,
                    tr("发现", "Seen"),
                    m.events_seen,
                    tr("新增", "Added"),
                    m.inserted_delta,
                    tr("已存", "Stored"),
                    m.stored_events
                ),
                sky,
            ));
            for (index, s) in center.sources.iter().enumerate() {
                let status = if s.error_key.is_some() {
                    tr("上次同步有问题", "Issues on last sync")
                } else if center.legacy.contains(&s.source.as_str()) {
                    tr("旧口径历史受保护", "Legacy history protected")
                } else if s.malformed_lines > 0 || s.oversized_lines > 0 {
                    tr("有解析警告", "Parsing warnings")
                } else if s.status == "ok" {
                    tr("已记录用量", "Usage recorded")
                } else {
                    tr("没有数据", "No data")
                };
                let mut line = div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(text!(format!(
                        "{} · {status} · {} {} · {} {} · {} {}",
                        source(&s.source),
                        tr("发现", "Seen"),
                        s.events_seen,
                        tr("新增", "Added"),
                        s.events_inserted,
                        tr("已存", "Stored"),
                        s.stored_events
                    )))
                    .child(metadata(
                        format!(
                            "{} {} · {} {} · {} {}",
                            tr("文件", "Files"),
                            s.files_processed,
                            tr("更改", "Changed"),
                            s.changed_files,
                            tr("跳过", "Skipped"),
                            s.skipped_files
                        ),
                        sky,
                    ));
                if s.malformed_lines
                    | s.oversized_lines
                    | s.skipped_lines
                    | s.accounting_anomaly_lines
                    != 0
                {
                    line = line.child(text!(format!(
                        "{} {} · {} {} · {} {} · {} {}",
                        tr("格式错误", "Malformed"),
                        s.malformed_lines,
                        tr("超长", "Oversized"),
                        s.oversized_lines,
                        tr("跳过行", "Skipped lines"),
                        s.skipped_lines,
                        tr("计量异常", "Accounting anomalies"),
                        s.accounting_anomaly_lines
                    )));
                }
                if s.lossy_rebuild_risk {
                    line = line.child(text!(tr(
                        "存在缺失文件，重建可能丢失记录。",
                        "Missing files. Rebuilding could lose records."
                    )));
                }
                body = body.child(line.id(("source", index)));
            }
            return body;
        }
        if section == Section::Diagnostics {
            body = body
                .child(heading(tr("运行环境", "Runtime")))
                .child(text!(format!(
                    "llmusage {} · {} {}",
                    env!("CARGO_PKG_VERSION"),
                    tr("数据库版本", "Schema"),
                    llmusage::store::latest_schema_version()
                )))
                .child(heading(tr(
                    "最近失败或中断",
                    "Recent failures or interruptions",
                )));
            if report.failures.is_empty() {
                body = body.child(
                    metadata(tr("最近没有失败记录。", "No recent failures.").into(), sky)
                        .id("no-failures"),
                );
            }
            for (index, run) in report.failures.iter().enumerate() {
                body = body.child(text!(id = ("failure", index), run_label(run, p)));
            }
            body = body.child(heading(tr("文件诊断", "File diagnostics")));
            if report.diagnostics.is_empty() {
                return body.child(metadata(
                    tr("没有已跟踪的文件。", "No tracked files.").into(),
                    sky,
                ));
            }
            for (index, d) in report.diagnostics.iter().enumerate() {
                body = body.child(
                    div()
                        .id(("diagnostic", index))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(text!(format!(
                            "{} · {} {} · {} {} · {} {}",
                            source(&d.source),
                            tr("在线", "Live"),
                            d.live_files,
                            tr("缺失", "Missing"),
                            d.missing_files,
                            tr("已删除", "Deleted"),
                            d.deleted_files
                        )))
                        .child(metadata(
                            format!(
                                "{} {} · {} {}",
                                tr("磁盘缺失", "Absent on disk"),
                                d.missing_file_count,
                                tr("受保护记录", "Protected records"),
                                d.protected_event_count
                            ),
                            sky,
                        ))
                        .when(d.lossy_rebuild_risk, |el| {
                            el.child(text!(tr(
                                "重建可能丢失历史，请先恢复缺失文件。",
                                "Restore missing files before rebuilding to avoid losing history."
                            )))
                        }),
                );
            }
            return body;
        }
        if self.scope.timezone == "local" {
            body = body.child(metadata(report.timezone.clone(), sky));
        }
        if report.rows.is_empty() {
            return body.child(text!(tr(
                "没有符合筛选条件的记录。",
                "No matching records."
            )));
        }
        let page = report.page;
        let pages = report.count.div_ceil(PAGE_SIZE);
        let title = match section {
            Section::Costs => tr("已知费用 · USD", "Known cost · USD"),
            Section::Models => tr("模型用量与计价", "Model usage and pricing"),
            Section::Hosts => tr("按主机", "By host"),
            Section::Sources => tr("按来源", "By source"),
            Section::Projects => tr("按项目", "By project"),
            _ => tr("用量趋势", "Usage trend"),
        };
        body = body.gap(px(8.)).child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(px(8.))
                .child(heading(title))
                .child(div().flex_1())
                .child(text!(format!(
                    "{} {} · {} / {pages}",
                    report.count,
                    p.unit(report.count as u64, "项", "row", "rows"),
                    page + 1
                )))
                .when(page > 0, |el| {
                    el.child(
                        self.actions
                            .button(
                                cx,
                                "status-previous",
                                tr("上一页", "Previous"),
                                42,
                                false,
                                sky,
                            )
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.turn_status_page(page - 1, window, cx)
                            })),
                    )
                })
                .when(page + 1 < pages, |el| {
                    el.child(
                        self.actions
                            .button(cx, "status-next", tr("下一页", "Next"), 43, false, sky)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.turn_status_page(page + 1, window, cx)
                            })),
                    )
                }),
        );
        let can_expand = |row: &Row| row.name.chars().nth(40).is_some();
        let expand_column = !compact && report.rows.iter().any(can_expand);
        let gap = px(12.);
        // 横排按较长的收起文案预留整列，短名称只留间距，不增加焦点或朗读节点。
        let expand_width = (sky.metrics.text(if p.english { 68. } else { 32. }) + px(20.))
            .max(sky.metrics.target());
        for (index, row) in report.rows.iter().enumerate() {
            let detail = row_detail(row, p);
            let tokens = grouped(row.tokens as u64);
            let unit = p.unit(row.tokens as u64, "Token", "token", "tokens");
            let reading = if let Some(events) = row.events {
                let records = p.unit(events as u64, "条记录", "record", "records");
                format!("{tokens} {unit} · {events} {records}")
            } else {
                format!("{tokens} {unit}")
            };
            let expanded = self.status.expanded == Some(index);
            let expandable = can_expand(row);
            let title = div()
                .flex()
                .gap(px(8.))
                .when(compact, |el| el.flex_col())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_weight(FontWeight::SEMIBOLD)
                        .when(expandable && !expanded, |name| name.truncate())
                        .child(text!(row.name.clone())),
                )
                .child(div().font_family(sky.numbers).child(text!(reading)));
            let mut line = div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .flex_1()
                .min_w_0()
                .child(title);
            if !detail.is_empty() {
                line = line.child(metadata(detail, sky));
            }
            let mut item = div().flex().items_center().gap(gap).child(line);
            if let Some(mut next) = row.filter(&self.scope) {
                let selected = self.scope == next;
                let label = match (section, selected) {
                    (Section::Hosts, true) => {
                        next.host_id.clear();
                        tr("清除主机", "Clear host")
                    }
                    (Section::Hosts, false) => tr("筛选主机", "Filter host"),
                    (_, true) => {
                        next.project_hash.clear();
                        tr("清除项目", "Clear project")
                    }
                    (_, false) => tr("筛选项目", "Filter project"),
                };
                item = item.child(
                    self.actions
                        .button(
                            cx,
                            ("status-filter", index),
                            label,
                            50 + index as isize,
                            selected,
                            sky,
                        )
                        .aria_label(format!("{label} · {}", row.name))
                        .on_click(cx.listener(move |view, _, _, cx| view.apply(next.clone(), cx))),
                );
            }
            if expandable {
                let label = if expanded {
                    tr("收起", "Collapse")
                } else {
                    tr("展开", "Expand")
                };
                item = item.child(
                    self.actions
                        .button(
                            cx,
                            ("status-expand", index),
                            label,
                            60 + index as isize,
                            false,
                            sky,
                        )
                        .when(expand_column, |button| button.w(expand_width))
                        .aria_expanded(expanded)
                        .aria_label(format!("{label} · {}", row.name))
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.status.expanded = (!expanded).then_some(index);
                            cx.notify();
                        })),
                );
            } else if expand_column {
                item = item.pr(expand_width + gap);
            }
            body = body.child(
                item.id(("distribution", index))
                    .role(gpui::Role::Group)
                    .accessibility_id(format!("status-row-{index}")),
            );
        }
        body
    }
}
