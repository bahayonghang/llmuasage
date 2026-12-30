use chrono::{DateTime, FixedOffset};
use gpui::{
    ClickEvent, Context, Div, FontWeight, MouseButton, Role, Window, div, prelude::*, px, relative,
    rgb, text,
};

use super::{Insights, Preferences, Sky, Target, Workbench, grouped};
use crate::{
    model::insights::{Band, Reading},
    theme::ChartMark,
};

fn period(instant: DateTime<FixedOffset>) -> String {
    if instant.timestamp() % 60 == 0 && instant.timestamp_subsec_nanos() == 0 {
        instant.format("%Y-%m-%d %H:%M %:z").to_string()
    } else {
        instant.format("%Y-%m-%d %H:%M:%S%.f %:z").to_string()
    }
}

fn probe(view: &mut Workbench, next: usize, cx: &mut Context<Workbench>) {
    if next != view.insights.cursor {
        view.insights.cursor = next;
        cx.notify();
    }
}

fn bar(height: f32, mark: ChartMark) -> Div {
    div()
        .flex_1()
        .h(relative(height))
        .when(height > 0., |bar| {
            // Keep a one-pixel nonzero value visible across a pattern gap.
            bar.min_h(px(1.)).border_t_1().border_color(rgb(mark.ink))
        })
        .bg(mark.fill())
}

fn column(
    index: usize,
    band: &Band,
    selected: bool,
    max: f32,
    sky: Sky,
    cx: &Context<Workbench>,
) -> Div {
    let mut marks = div()
        .flex()
        .items_end()
        .justify_center()
        .w(relative(0.84))
        .max_w(px(88.))
        .h_full();
    if let Some(Reading {
        total,
        input,
        output,
    }) = band.reading
    {
        if total == 0 && input == 0 && output == 0 {
            marks = marks.child(div().w_full().h(px(2.)).bg(rgb(sky.ink)));
        } else {
            let series = |value: u64, mark| bar(value as f32 / max, mark);
            let [all, incoming, outgoing] = sky.overview_marks();
            marks = marks
                .child(series(total, all))
                .child(series(input, incoming))
                .child(series(output, outgoing));
        }
    } else {
        marks = marks.items_center().child(
            div()
                .h(px(2.))
                .w_full()
                .max_w(px(16.))
                .bg(rgb(sky.secondary)),
        );
    }
    div()
        .w(relative(band.width))
        .h_full()
        .flex_shrink_0()
        .flex()
        .justify_center()
        .relative()
        .when(sky.high_contrast, |col| col.pt(px(8.)))
        .when(selected, |col| {
            col.bg(rgb(sky.rail)).child(
                div()
                    .absolute()
                    .top_0()
                    .w_full()
                    .h(px(2.))
                    .bg(rgb(sky.focus)),
            )
        })
        .on_mouse_move(cx.listener(move |view, _, _, cx| probe(view, index, cx)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, _, _, cx| probe(view, index, cx)),
        )
        .child(marks)
}

pub(super) fn chart(
    data: &Insights,
    index: usize,
    target: &Target,
    p: Preferences,
    sky: Sky,
    cx: &Context<Workbench>,
) -> Div {
    let [all, incoming, outgoing] = sky.overview_marks();
    let title = p.tr("Token 趋势", "Token trend");
    let band = &data.bands[index];
    let n = data.bands.len();
    let start = period(band.start);
    let end = period(band.end);
    let values = match band.reading {
        Some(r) => format!(
            "{} · {}   {} · {}   {} · {}",
            p.tr("Token", "Tokens"),
            grouped(r.total),
            p.tr("非缓存输入", "Non-cached input"),
            grouped(r.input),
            p.tr("输出", "Output"),
            grouped(r.output)
        ),
        None => p.tr("缺口 · 无记录", "Gap · No records").to_owned(),
    };
    let hint = p.tr("方向键查看时段", "Arrow keys: inspect periods");
    let reveal = target.anchor.clone();
    let plot = div()
        .id("overview-trend")
        .accessibility_id("overview-trend")
        .track_focus(&target.focus)
        .anchor_scroll(Some(target.anchor.clone()))
        .role(Role::Button)
        .aria_label(title)
        .aria_keyshortcuts("ArrowLeft ArrowRight Home End")
        .aria_description(hint)
        .aria_value(format!("{start} → {end} · {values}"))
        .flex()
        .flex_col()
        .gap(sky.metrics.gap(8.))
        .p(sky.metrics.gap(8.))
        .rounded(px(8.))
        .border_2()
        .border_color(gpui::transparent_black())
        .bg(rgb(sky.sheet))
        .hover(move |s| s.border_color(rgb(sky.secondary)))
        .focus(move |s| sky.focus_outline(s))
        .on_key_down(
            cx.listener(move |view, event: &gpui::KeyDownEvent, window, cx| {
                let current = view.insights.cursor;
                let next = match event.keystroke.key.as_str() {
                    "left" | "up" => current.saturating_sub(1),
                    "right" | "down" => (current + 1).min(n - 1),
                    "home" => 0,
                    "end" => n - 1,
                    _ => return,
                };
                cx.stop_propagation();
                // ScrollAnchor writes the offset on the next frame. Key-up can
                // consume an earlier redraw even when the cursor stays put.
                reveal.scroll_to(window, cx);
                window.on_next_frame(|window, _| window.refresh());
                probe(view, next, cx);
            }),
        )
        .on_click(cx.listener(move |view, event, window: &mut Window, cx| {
            if matches!(event, ClickEvent::Keyboard(_)) {
                probe(view, (view.insights.cursor + 1) % n, cx);
            } else if let Some(targets) = &view.insights.controls {
                window.focus(&targets[0].focus, cx);
            }
        }))
        .child(
            div()
                .flex()
                .flex_wrap()
                .justify_between()
                .gap(sky.metrics.gap(8.))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(crate::theme::type_size(16.))
                        .child(title),
                )
                .child(div().text_color(rgb(sky.secondary)).child(hint)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(sky.metrics.gap(12.))
                .children(
                    [
                        (p.tr("总量", "Total"), all, sky.ink, sky.sheet),
                        (
                            p.tr("非缓存输入", "Non-cached input"),
                            incoming,
                            sky.input,
                            sky.input_wash,
                        ),
                        (
                            p.tr("输出", "Output"),
                            outgoing,
                            sky.output,
                            sky.output_wash,
                        ),
                    ]
                    .map(|(label, mark, ink, wash)| {
                        div()
                            .id(label)
                            .flex()
                            .items_center()
                            .gap(sky.metrics.gap(4.))
                            .child(div().size(sky.metrics.px(12.)).bg(mark.fill()))
                            .child(div().text_color(rgb(ink)).bg(rgb(wash)).child(text!(label)))
                    }),
                )
                .when(data.bands.iter().any(|b| b.reading.is_none()), |legend| {
                    legend.child(text!(p.tr("短横线：无记录", "Dash: no records")))
                }),
        )
        .child(
            div()
                .flex()
                .justify_between()
                .text_color(rgb(sky.secondary))
                .child(text!(format!("{} Token", grouped(data.peak))))
                .child(text!(format!("{} / {n}", index + 1))),
        )
        .child(
            div()
                .w_full()
                .h(sky.metrics.px(112.))
                .flex()
                .border_b_1()
                .border_color(rgb(sky.secondary))
                .children(
                    data.bands
                        .iter()
                        .enumerate()
                        .map(|(i, b)| column(i, b, i == index, data.peak.max(1) as f32, sky, cx)),
                ),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .justify_between()
                .gap(sky.metrics.gap(8.))
                .text_color(rgb(sky.secondary))
                .child(text!(
                    data.bands[0].start.format("%Y-%m-%d %H:%M %:z").to_string()
                ))
                .child(text!(
                    data.bands[n - 1]
                        .end
                        .format("%Y-%m-%d %H:%M %:z")
                        .to_string()
                )),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap(sky.metrics.gap(8.))
                .child(text!(start))
                .child("→")
                .child(text!(end)),
        )
        .child(
            div()
                .id("trend-readout")
                .accessibility_id("overview-reading")
                .role(Role::Status)
                .aria_label(values.clone())
                .child(text!(values)),
        );
    div().child(plot)
}
