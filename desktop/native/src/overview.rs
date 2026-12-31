use gpui::{Div, FontWeight, Role, div, prelude::*, px, rgb, text};

use crate::{
    model::{LoadError, Summary},
    prefs::Preferences,
    readings::{cost, cost_parts, grouped},
    scope::Scope,
    theme::Sky,
};

fn reading(sky: Sky, value: String, size: f32) -> Div {
    div()
        .font_family(sky.numbers)
        .font_weight(FontWeight::NORMAL)
        .whitespace_nowrap()
        .text_size(crate::theme::type_size(size))
        .line_height(crate::theme::type_size(size + 8.))
        .child(text!(value))
}

fn cost_reading(sky: Sky, data: &Summary, english: bool, size: f32) -> impl IntoElement {
    let (amount, suffix) = cost_parts(data.cost, data.priced, data.events, english);
    let full = cost(data.cost, data.priced, data.events, english);
    div()
        .id("cost-value")
        .role(Role::Group)
        .aria_label(full)
        .flex()
        .flex_wrap()
        .items_baseline()
        .font_weight(FontWeight::NORMAL)
        .text_size(crate::theme::type_size(size))
        .line_height(crate::theme::type_size(size + 8.))
        .when(!amount.is_empty(), |el| {
            el.child(
                div()
                    .font_family(sky.numbers)
                    .whitespace_nowrap()
                    .child(amount),
            )
        })
        .when_some(suffix, |el, label| el.child(text!(label)))
}

// Repeated text! sites need distinct GPUI element paths. Without them,
// AccessKit publishes only the first reading from each helper.
fn metric(label: &'static str, value: String, sky: Sky) -> impl IntoElement {
    div()
        .id(label)
        .flex()
        .flex_col()
        .child(div().text_color(rgb(sky.secondary)).child(text!(label)))
        .child(reading(sky, value, 16.))
}

fn series(sky: Sky, label: &'static str, value: u64, ink: u32, wash: u32) -> impl IntoElement {
    div()
        .id(label)
        .flex_grow(1.)
        .min_w_0()
        .flex()
        .flex_col()
        .rounded(px(8.))
        .px(sky.metrics.gap(12.))
        .py(sky.metrics.gap(8.))
        .bg(rgb(wash))
        .text_color(rgb(ink))
        .child(text!(label))
        .child(reading(sky, grouped(value), 20.))
}

fn totals(data: &Summary, prefs: Preferences, sky: Sky, compact: bool) -> Div {
    let tr = |zh, en| prefs.tr(zh, en);
    let total = div()
        .id("total")
        .flex()
        .flex_col()
        .child(
            div()
                .text_color(rgb(sky.secondary))
                .child(text!(tr("Token 总量", "Total tokens"))),
        )
        .child(reading(sky, grouped(data.tokens), 36.));
    let fees = div()
        .id("cost")
        .flex()
        .flex_col()
        .child(
            div()
                .text_color(rgb(sky.secondary))
                .child(text!(tr("已知费用 · USD", "Known cost · USD"))),
        )
        .child(cost_reading(sky, data, prefs.english, 20.))
        .child(
            div()
                .id("coverage")
                .flex()
                .flex_wrap()
                .gap(sky.metrics.gap(8.))
                .child(text!(tr("已计价记录", "Priced records")))
                .child(reading(
                    sky,
                    format!("{} / {}", grouped(data.priced), grouped(data.events)),
                    14.,
                )),
        );
    let counts = div()
        .flex()
        .gap(sky.metrics.gap(24.))
        .child(metric(tr("记录", "Records"), grouped(data.events), sky))
        .child(metric(tr("会话", "Sessions"), grouped(data.sessions), sky));
    let channels = div()
        .flex()
        .gap(sky.metrics.gap(8.))
        .flex_grow(1.)
        .when(
            compact
                && (sky.metrics.text(14.) > px(18.)
                    || data.input.max(data.output) >= 1_000_000_000_000),
            |row| row.flex_col(),
        )
        .child(series(
            sky,
            tr("非缓存输入 · Token", "Non-cached input · Token"),
            data.input,
            sky.input,
            sky.input_wash,
        ))
        .child(series(
            sky,
            tr("输出 · Token", "Output · Token"),
            data.output,
            sky.output,
            sky.output_wash,
        ));
    let cache = div()
        .flex()
        .flex_wrap()
        .justify_between()
        .items_center()
        .gap(sky.metrics.gap(16.))
        .child(metric(
            tr("缓存读取 · Token", "Cache read · Token"),
            grouped(data.cache_read),
            sky,
        ))
        .child(metric(
            tr("缓存写入 · Token", "Cache write · Token"),
            grouped(data.cache_creation),
            sky,
        ))
        .child(metric(
            tr("命中占比", "Cache read share"),
            data.cache_read_share.map_or_else(
                || tr("无可计算输入", "No input").to_owned(),
                |share| format!("{:.2}%", share * 100.),
            ),
            sky,
        ));
    let diagnostics = div()
        .flex()
        .flex_wrap()
        .gap(sky.metrics.gap(12.))
        .child(text!(format!(
            "{} · {} Token",
            tr(
                "推理（诊断，不另加）",
                "Reasoning (diagnostic, not added again)"
            ),
            grouped(data.reasoning)
        )))
        .when(data.separate_reasoning > 0, |row| {
            row.child(text!(format!(
                "{} · {} Token",
                tr(
                    "其中已单列计入总量",
                    "Of which counted outside visible output"
                ),
                grouped(data.separate_reasoning)
            )))
        })
        .when(data.unclassified > 0, |row| {
            row.child(text!(format!(
                "{} · {} Token",
                tr("分量不足，未分类", "Unclassified (missing components)"),
                grouped(data.unclassified)
            )))
        })
        .when(data.excess > 0, |row| {
            row.child(text!(format!(
                "{} · {} Token",
                tr("分量超出总量", "Excess components above total"),
                grouped(data.excess)
            )))
        });
    div()
        .flex()
        .flex_col()
        .gap(sky.metrics.gap(16.))
        .child(
            div()
                .flex()
                .flex_wrap()
                .justify_between()
                .gap(sky.metrics.gap(16.))
                .child(total)
                .child(fees)
                .child(counts),
        )
        .child(
            div()
                .flex()
                .when(compact, |row| row.flex_col())
                .gap(sky.metrics.gap(16.))
                .child(channels)
                .child(cache),
        )
        .child(diagnostics)
}

fn message(message: &'static str) -> Div {
    div().py(px(24.)).child(
        div()
            .id("message")
            .role(Role::Status)
            .aria_label(message)
            .child(message),
    )
}

pub(crate) fn rolling_anchor(data: &Summary, p: Preferences) -> Option<String> {
    (data.scope.preset == "rolling24h").then(|| {
        format!(
            "{} {}",
            p.tr("截止", "Through"),
            data.cutoff.format("%F %T UTC")
        )
    })
}

fn scope_summary(data: &Summary, applied: &Scope, prefs: Preferences, sky: Sky) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(sky.metrics.gap(16.))
        .text_color(rgb(sky.secondary))
        .child(text!(if applied.source.is_empty() {
            prefs.tr("全部来源", "All sources").to_owned()
        } else {
            applied.source.clone()
        }))
        .child(text!(applied.period_label(prefs)))
        .when_some(rolling_anchor(data, prefs), |row, label| {
            row.child(text!(label))
        })
        .children(
            [
                (prefs.tr("模型", "Model"), &applied.model),
                (prefs.tr("主机", "Host"), &applied.host_id),
                (prefs.tr("项目", "Project"), &applied.project_hash),
            ]
            .into_iter()
            .enumerate()
            .filter(|(_, (_, value))| !value.is_empty())
            .map(|(index, (name, value))| {
                div()
                    .id(("scope-dimension", index))
                    .min_w_0()
                    .max_w_full()
                    .truncate()
                    .child(text!(format!("{name} · {value}")))
            }),
        )
        .child(text!(format!(
            "{} · {}",
            prefs.tr("时区", "Time zone"),
            data.timezone
        )))
}

fn body(data: &Summary, prefs: Preferences, sky: Sky, compact: bool, show_scope: bool) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(sky.metrics.gap(12.))
        .when(show_scope, |column| {
            column
                .child(scope_summary(data, &data.scope, prefs, sky))
                .child(div().h(px(1.)).bg(rgb(sky.divider)))
        })
        .child(if data.events == 0 {
            message(if data.scope.has_constraints() {
                prefs.tr(
                    "没有符合筛选条件的记录。",
                    "No records match these filters.",
                )
            } else {
                prefs.tr(
                    "还没有用量记录。同步后，选择“刷新”查看。",
                    "No usage recorded yet. Choose Refresh after syncing.",
                )
            })
        } else {
            totals(data, prefs, sky, compact)
        })
        .when(data.legacy, |column| {
            column.child(div().text_color(rgb(sky.secondary)).child(text!(prefs.tr(
                "包含旧口径历史。数据已保留，未执行重建。",
                "Includes history using earlier token accounting. No data was rebuilt.",
            ))))
        })
}

pub fn render(
    data: Option<&Result<Summary, LoadError>>,
    prefs: Preferences,
    sky: Sky,
    compact: bool,
    show_scope: bool,
) -> gpui::Stateful<Div> {
    let content = match data {
        None => message(prefs.tr("正在读取本地用量…", "Reading local usage…")),
        Some(Ok(data)) => body(data, prefs, sky, compact, show_scope),
        Some(Err(error)) => message(error.message(prefs)),
    };
    div()
        .id("data")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .child(content)
}

impl LoadError {
    pub fn message(self, prefs: Preferences) -> &'static str {
        match self {
            LoadError::Changed => prefs.tr(
                "读取期间数据已更改。请刷新。",
                "Data changed during the read. Refresh to reload.",
            ),
            LoadError::Cancelled => prefs.tr("读取已取消。", "Read cancelled."),
            LoadError::TooNew => prefs.tr(
                "此数据库需要更新版本的 llmusage。未写入数据。",
                "This database requires a newer llmusage. No data was written.",
            ),
            LoadError::Locked => prefs.tr(
                "数据库正忙。请在写入完成后刷新。",
                "Database busy. Refresh after the current write finishes.",
            ),
            LoadError::Timeout => prefs.tr(
                "读取用量超时。请刷新重试。",
                "Reading usage timed out. Choose Refresh to retry.",
            ),
            LoadError::Failed => prefs.tr(
                "无法读取本地数据库。请检查文件和权限后刷新。",
                "Cannot read the local database. Check the file and permissions, then refresh.",
            ),
        }
    }
}
