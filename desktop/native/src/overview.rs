use gpui::{Div, FontWeight, Role, div, prelude::*, px, rgb, text};

use crate::{
    model::{LoadError, Summary},
    prefs::Preferences,
    readings::{cost, grouped},
    scope::Scope,
    theme::Sky,
};

fn reading(value: String, size: f32) -> Div {
    div()
        .font_family("Consolas")
        .text_size(px(size))
        .line_height(px(size + 8.))
        .child(text!(value))
}

fn pair(id: &'static str, label: &'static str, value: String, sky: Sky) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .child(div().text_color(rgb(sky.secondary)).child(text!(label)))
        .child(reading(value, 16.))
}

fn series(
    id: &'static str,
    label: &'static str,
    value: u64,
    ink: u32,
    wash: u32,
) -> impl IntoElement {
    div()
        .id(id)
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(8.))
        .rounded(px(8.))
        .p(px(16.))
        .bg(rgb(wash))
        .text_color(rgb(ink))
        .child(div().font_weight(FontWeight::SEMIBOLD).child(text!(label)))
        .child(reading(grouped(value), 24.))
}

fn totals(data: &Summary, prefs: Preferences, sky: Sky, compact: bool) -> Div {
    let tr = |zh, en| prefs.tr(zh, en);
    let total = div()
        .id("total")
        .flex_1()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .text_color(rgb(sky.secondary))
                .child(text!(tr("Token 总量", "Total tokens"))),
        )
        .child(reading(grouped(data.tokens), 36.));
    let fees = div()
        .id("cost")
        .flex_1()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .text_color(rgb(sky.secondary))
                .child(text!(tr("已知费用 · USD", "Known cost · USD"))),
        )
        .child(reading(
            cost(data.cost, data.priced, data.events, prefs.english),
            20.,
        ))
        .child(pair(
            "coverage",
            tr("已计价记录", "Priced records"),
            format!("{} / {}", grouped(data.priced), grouped(data.events)),
            sky,
        ));
    let counts = div()
        .flex()
        .gap(px(16.))
        .child(div().flex_1().child(pair(
            "events",
            tr("记录", "Records"),
            grouped(data.events),
            sky,
        )))
        .child(div().flex_1().child(pair(
            "sessions",
            tr("会话", "Sessions"),
            grouped(data.sessions),
            sky,
        )));
    let breakdown = div()
        .flex()
        .gap(px(16.))
        .child(series(
            "input",
            tr("输入", "Input"),
            data.input,
            sky.input,
            sky.input_wash,
        ))
        .child(series(
            "output",
            tr("输出", "Output"),
            data.output,
            sky.output,
            sky.output_wash,
        ));
    let detail = div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(pair(
            "cache-read",
            tr("缓存读取", "Cache read"),
            grouped(data.cache_read),
            sky,
        ))
        .child(pair(
            "cache-write",
            tr("缓存创建", "Cache creation"),
            grouped(data.cache_creation),
            sky,
        ))
        .child(pair(
            "reasoning",
            tr("推理输出", "Reasoning output"),
            grouped(data.reasoning),
            sky,
        ));
    div()
        .flex()
        .flex_col()
        .gap(px(if compact { 20. } else { 28. }))
        .child(div().flex().gap(px(16.)).child(total).child(fees))
        .child(counts)
        .child(div().h(px(1.)).bg(rgb(sky.divider)))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(16.))
                .child(text!(tr("Token 明细", "Token details"))),
        )
        .child(breakdown)
        .child(detail)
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

fn body(data: &Summary, applied: &Scope, prefs: Preferences, sky: Sky, compact: bool) -> Div {
    let scope = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(16.))
        .text_color(rgb(sky.secondary))
        .child(text!(if applied.source.is_empty() {
            prefs.tr("全部来源", "All sources").to_owned()
        } else {
            applied.source.clone()
        }))
        .child(text!(applied.period_label(prefs)))
        .children(
            [
                (prefs.tr("模型", "Model"), &applied.model),
                (prefs.tr("主机", "Host"), &applied.host_id),
                (prefs.tr("项目", "Project"), &applied.project_hash),
            ]
            .into_iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(name, value)| {
                div()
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
        )));
    div()
        .flex()
        .flex_col()
        .gap(px(24.))
        .child(scope)
        .child(div().h(px(1.)).bg(rgb(sky.divider)))
        .when(data.legacy, |column| {
            column.child(text!(prefs.tr(
                "包含旧口径历史。数据已保留，未执行重建。",
                "Includes history using earlier token accounting. No data was rebuilt.",
            )))
        })
        .child(if data.events == 0 {
            message(if applied.has_constraints() {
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
}

pub fn render(
    data: Option<&Result<Summary, LoadError>>,
    applied: &Scope,
    prefs: Preferences,
    sky: Sky,
    compact: bool,
) -> impl IntoElement + use<> {
    let content = match data {
        None => message(prefs.tr("正在读取本地用量…", "Reading local usage…")),
        Some(Ok(data)) => body(data, applied, prefs, sky, compact),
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
