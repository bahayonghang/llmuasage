use gpui::{
    Div, Font, FontWeight, Pixels, Role, Stateful, div, prelude::*, px, relative, rgb, text,
};

use crate::{
    model::{LoadError, Summary},
    prefs::Preferences,
    readings::{Headline, grouped, headline},
    theme::Sky,
    workbench::Hint,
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

fn cost_reading(sky: Sky, data: &Summary, p: Preferences, font: &Font) -> impl IntoElement {
    let Headline {
        amount,
        status,
        full,
    } = headline(data.cost, data.priced, data.events, p.english);
    div()
        .id("cost-value")
        .role(Role::Group)
        .aria_label(full.clone())
        .tooltip(Hint::tooltip(full, font.clone(), sky))
        .flex()
        .flex_wrap()
        .items_baseline()
        .text_size(crate::theme::type_size(20.))
        .line_height(crate::theme::type_size(28.))
        .when(!amount.is_empty(), |el| {
            el.child(
                div()
                    .font_family(sky.numbers)
                    .whitespace_nowrap()
                    .child(amount),
            )
        })
        .when_some(status, |el, label| el.child(text!(label)))
}

// Repeated text! sites need distinct GPUI element paths. Without them,
// AccessKit publishes only the first reading from each helper.
fn metric(label: &'static str, value: String, size: f32, sky: Sky) -> Stateful<Div> {
    div()
        .id(label)
        .flex()
        .flex_col()
        .child(div().text_color(rgb(sky.secondary)).child(text!(label)))
        .child(reading(sky, value, size))
}

/// How many readings of equal rank fit side by side.
fn columns(sky: Sky, width: Pixels) -> u8 {
    // The widest label, or a total of a trillion at the same size.
    let cell = sky.metrics.text(176.);
    match f32::from(width) / f32::from(cell) {
        fit if fit >= 4. => 4,
        fit if fit >= 2. => 2,
        _ => 1,
    }
}

/// One row of readings on the same column edges as the next row. A reading
/// too long for its column takes more of the line, or a line of its own.
fn row<const N: usize>(columns: u8, cells: [Div; N], sky: Sky) -> Div {
    // The first column also holds the total, which is set larger than the rest.
    let (first, other) = match columns {
        4 => (0.28, 0.2),
        2 => (0.45, 0.45),
        _ => (1., 1.),
    };
    div()
        .flex()
        .flex_wrap()
        .gap_x(sky.metrics.gap(16.))
        .gap_y(sky.metrics.gap(12.))
        .children(cells.into_iter().enumerate().map(|(index, cell)| {
            let share = if index == 0 { first } else { other };
            cell.flex_grow(1.).flex_basis(relative(share))
        }))
}

fn totals(data: &Summary, prefs: Preferences, sky: Sky, font: &Font, width: Pixels) -> Div {
    let tr = |zh, en| prefs.tr(zh, en);
    let columns = columns(sky, width);
    let fees = div()
        .id("cost")
        .flex()
        .flex_col()
        .child(
            div()
                .text_color(rgb(sky.secondary))
                .child(text!(tr("已知费用 · USD", "Known cost · USD"))),
        )
        .child(cost_reading(sky, data, prefs, font))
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
    let share = data.cache_read_share.map_or_else(
        || tr("无可计算输入", "No input").to_owned(),
        |share| format!("{:.2}%", share * 100.),
    );
    let counts = div()
        .flex()
        .flex_wrap()
        .gap_x(sky.metrics.gap(24.))
        .child(metric(
            tr("记录", "Records"),
            grouped(data.events),
            20.,
            sky,
        ))
        .child(metric(
            tr("会话", "Sessions"),
            grouped(data.sessions),
            20.,
            sky,
        ));
    let channel = |label, value| div().child(metric(label, grouped(value), 16., sky));
    div()
        .flex()
        .flex_col()
        .gap(sky.metrics.gap(12.))
        .child(row(
            columns,
            [
                div().child(metric(
                    tr("Token 总量", "Total tokens"),
                    grouped(data.tokens),
                    36.,
                    sky,
                )),
                div().child(fees),
                div().child(metric(
                    tr("缓存命中占比", "Cache read share"),
                    share,
                    20.,
                    sky,
                )),
                counts,
            ],
            sky,
        ))
        .child(row(
            columns,
            [
                channel(
                    tr("非缓存输入 · Token", "Non-cached input · Token"),
                    data.input,
                ),
                channel(tr("输出 · Token", "Output · Token"), data.output),
                channel(
                    tr("缓存读取 · Token", "Cache read · Token"),
                    data.cache_read,
                ),
                channel(
                    tr("缓存写入 · Token", "Cache write · Token"),
                    data.cache_creation,
                ),
            ],
            sky,
        ))
        .child(diagnostics(data, prefs, sky))
}

fn diagnostics(data: &Summary, prefs: Preferences, sky: Sky) -> Div {
    let tr = |zh, en| prefs.tr(zh, en);
    let tokens = |label: &'static str, value| {
        div()
            .id(label)
            .min_w_0()
            .child(text!(format!("{label} · {} Token", grouped(value))))
    };
    div()
        .flex()
        .flex_wrap()
        .gap_x(sky.metrics.gap(12.))
        .child(tokens(
            tr(
                "推理（诊断，不另加）",
                "Reasoning (diagnostic, not added again)",
            ),
            data.reasoning,
        ))
        .when(data.separate_reasoning > 0, |row| {
            row.child(tokens(
                tr(
                    "其中已单列计入总量",
                    "Of which counted outside visible output",
                ),
                data.separate_reasoning,
            ))
        })
        .when(data.unclassified > 0, |row| {
            row.child(tokens(
                tr("分量不足，未分类", "Unclassified (missing components)"),
                data.unclassified,
            ))
        })
        .when(data.excess > 0, |row| {
            row.child(tokens(
                tr("分量超出总量", "Excess components above total"),
                data.excess,
            ))
        })
        .when(data.legacy, |row| row.child(legacy(prefs, sky)))
}

fn legacy(prefs: Preferences, sky: Sky) -> Div {
    div()
        .min_w_0()
        .text_color(rgb(sky.secondary))
        .child(text!(prefs.tr(
            "包含旧口径历史。数据已保留，未执行重建。",
            "Includes history using earlier token accounting. No data was rebuilt.",
        )))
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

/// What the readings cover. It stays true of them while a newer read is pending.
pub(crate) fn applied_scope(data: &Summary, prefs: Preferences, sky: Sky) -> Div {
    let applied = &data.scope;
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(sky.metrics.gap(16.))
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

/// The readings above the trend. Pass the width they can use.
pub fn summary(
    data: Option<&Result<Summary, LoadError>>,
    prefs: Preferences,
    sky: Sky,
    font: &Font,
    width: Pixels,
    show_scope: bool,
) -> Div {
    let data = match data {
        None => return message(prefs.tr("正在读取本地用量…", "Reading local usage…")),
        Some(Err(error)) => return message(error.message(prefs)),
        Some(Ok(data)) => data,
    };
    let column = div()
        .flex()
        .flex_col()
        .gap(sky.metrics.gap(12.))
        .when(show_scope, |column| {
            column
                .child(applied_scope(data, prefs, sky))
                .child(div().h(px(1.)).bg(rgb(sky.divider)))
        });
    if data.events > 0 {
        return column.child(totals(data, prefs, sky, font, width));
    }
    column
        .child(message(if data.scope.has_constraints() {
            prefs.tr(
                "没有符合筛选条件的记录。",
                "No records match these filters.",
            )
        } else {
            prefs.tr(
                "还没有用量记录。同步后，选择“刷新”查看。",
                "No usage recorded yet. Choose Refresh after syncing.",
            )
        }))
        .when(data.legacy, |column| column.child(legacy(prefs, sky)))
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
