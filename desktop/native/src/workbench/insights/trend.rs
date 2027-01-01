use chrono::{DateTime, FixedOffset};
use gpui::{
    Bounds, ClickEvent, Context, Div, FontWeight, MouseButton, Pixels, Role, Window, canvas, div,
    fill, point, prelude::*, px, relative, rgb, text,
};

use super::{
    Insights, Preferences, Sky, Target, Workbench,
    basis::{describe, excess_note, part_names},
    grouped,
    stack::{Segment, stack},
};
use crate::model::insights::{Band, Basis};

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

/// Draws one stacked bar on whole device pixels, whatever size it is given.
fn bar(parts: [u64; 3], peak: u64, sky: Sky) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let scale = window.scale_factor();
            let device = |length: Pixels| (f32::from(length) * scale).round();
            let hair = device(px(1.)).max(1.);
            let (left, bottom) = (device(bounds.left()), device(bounds.bottom()));
            // Even a hundred narrow periods keep a clear line between them.
            let cell = device(bounds.right()) - left;
            let space = (cell * 0.16).round().max(hair);
            let width = (cell - space).min(device(px(88.))).max(hair);
            let left = left + ((cell - width) / 2.).floor().max(0.);
            let right = left + width;
            let plot = (bottom - device(bounds.top())).max(0.);
            let area = |base: f32, height: f32| {
                let at = |x: f32, y: f32| point(px(x / scale), px(y / scale));
                Bounds::from_corners(at(left, bottom - base - height), at(right, bottom - base))
            };
            let placed = stack(parts, peak, plot as u32, hair as u32);
            for (segment, mark) in placed.into_iter().zip(sky.stack_marks()) {
                let Some(Segment { base, height }) = segment else {
                    continue;
                };
                let (base, height) = (base as f32, height as f32);
                window.paint_quad(fill(area(base, height), mark.fill()));
                if sky.high_contrast {
                    // A thin part must not fall into a gap of its pattern.
                    window.paint_quad(fill(area(base + height - hair, hair), rgb(mark.ink)));
                }
            }
        },
    )
    .size_full()
}

/// A short line, not a bar: on the baseline for zero, halfway up for a gap.
fn tick(ink: u32) -> Div {
    div()
        .w(relative(0.84))
        .max_w(px(16.))
        .h(px(2.))
        .bg(rgb(ink))
}

fn column(
    index: usize,
    band: &Band,
    selected: bool,
    (basis, peak): (Basis, u64),
    sky: Sky,
    cx: &Context<Workbench>,
) -> Div {
    let mark = match band.reading.map(|reading| reading.parts(basis)) {
        None => tick(sky.secondary).self_center().into_any_element(),
        Some([0, 0, 0]) => tick(sky.ink).self_end().into_any_element(),
        Some(parts) => bar(parts, peak, sky).into_any_element(),
    };
    div()
        .w(relative(band.width))
        .h_full()
        .flex_shrink_0()
        .flex()
        .justify_center()
        .relative()
        // The tallest bar stays clear of the selection marker.
        .pt(px(if sky.high_contrast { 8. } else { 4. }))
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
        .child(mark)
}

/// The plot is never shorter than this, and may take as much again.
const PLOT: f32 = 180.;

pub(super) fn spare(sky: Sky) -> Pixels {
    sky.metrics.px(PLOT)
}

/// What one frame of the chart shows.
pub(super) struct Chart<'a> {
    pub data: &'a Insights,
    /// The period under the marker.
    pub index: usize,
    pub basis: Basis,
    pub cutoff: Option<String>,
    pub narrow: bool,
    pub target: &'a Target,
}

/// The chart takes the height it is given and passes it on to the plot. Every
/// line around the plot is one the first screen has to hold, so a wide chart
/// puts short texts side by side.
pub(super) fn chart(
    view: Chart,
    p: Preferences,
    sky: Sky,
    cx: &Context<Workbench>,
) -> gpui::Stateful<Div> {
    let Chart {
        data,
        index,
        basis,
        cutoff,
        narrow,
        target,
    } = view;
    let peak = data.peak(basis);
    let title = p.tr("Token 趋势", "Token trend");
    let band = &data.bands[index];
    let n = data.bands.len();
    let start = period(band.start);
    let end = period(band.end);
    let values = describe(band.reading, basis, p);
    let hint = p.tr("方向键查看时段", "Arrow keys: inspect periods");
    let reveal = target.anchor.clone();
    let line = || {
        div()
            .flex()
            .flex_shrink_0()
            .flex_wrap()
            .items_center()
            .gap_x(sky.metrics.gap(12.))
    };
    let selected = || {
        line()
            .gap_x(sky.metrics.gap(8.))
            .child(text!(format!("{} / {n}", index + 1)))
            .child(text!(start.clone()))
            .child("→")
            .child(text!(end.clone()))
    };
    div()
        .id("overview-trend")
        .accessibility_id("overview-trend")
        .track_focus(&target.focus)
        .relative()
        .child(target.anchor.mark())
        .role(Role::Button)
        .aria_label(title)
        .aria_keyshortcuts("ArrowLeft ArrowRight Home End")
        .aria_description(hint)
        .aria_value(format!("{start} → {end} · {values}"))
        .flex()
        .flex_col()
        .flex_grow(1.)
        .flex_shrink_0()
        .gap(sky.metrics.gap(4.))
        .p(sky.metrics.gap(8.))
        .rounded(px(8.))
        .border_2()
        .border_color(rgb(sky.divider))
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
                // The wheel may have moved the chart away since the last key.
                reveal.reveal(window);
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
            line()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(crate::theme::type_size(16.))
                        .child(title),
                )
                .child(text!(p.tr("自下而上", "Bottom to top")))
                .children(
                    part_names(p)
                        .into_iter()
                        .zip(sky.stack_marks())
                        .skip(if basis == Basis::Composition { 0 } else { 1 })
                        .map(|(label, mark)| {
                            div()
                                .id(label)
                                .flex()
                                .items_center()
                                .gap(sky.metrics.gap(4.))
                                .child(div().size(sky.metrics.px(12.)).bg(mark.fill()))
                                .child(text!(label))
                        }),
                )
                .when(
                    data.bands
                        .iter()
                        .any(|b| b.reading.is_some_and(|r| r.parts(basis) == [0; 3])),
                    |legend| legend.child(text!(p.tr("底部短横：0", "Dash on the baseline: 0"))),
                )
                .when(data.bands.iter().any(|b| b.reading.is_none()), |legend| {
                    legend.child(text!(p.tr("短横线：无记录", "Dash: no records")))
                }),
        )
        .child(
            line()
                .text_color(rgb(sky.secondary))
                .child(text!(format!("{} Token", grouped(peak))))
                .children(
                    excess_note(data, basis, p).map(|note| div().min_w_0().child(text!(note))),
                )
                .children(cutoff.map(|cutoff| text!(cutoff)))
                .child(div().ml_auto().child(hint)),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_grow(1.)
                .flex_shrink_0()
                .flex_basis(sky.metrics.px(PLOT))
                .border_b_1()
                .border_color(rgb(sky.secondary))
                .children(
                    data.bands
                        .iter()
                        .enumerate()
                        .map(|(i, b)| column(i, b, i == index, (basis, peak), sky, cx)),
                ),
        )
        .child(
            line()
                .justify_between()
                .text_color(rgb(sky.secondary))
                .child(text!(
                    data.bands[0].start.format("%Y-%m-%d %H:%M %:z").to_string()
                ))
                // Between the ends of the axis it cannot be taken for either.
                .when(!narrow, |axis| {
                    axis.child(selected().text_color(rgb(sky.ink)))
                })
                .child(text!(
                    data.bands[n - 1]
                        .end
                        .format("%Y-%m-%d %H:%M %:z")
                        .to_string()
                )),
        )
        .when(narrow, |chart| chart.child(selected()))
        .child(
            div()
                .id("trend-readout")
                .accessibility_id("overview-reading")
                .role(Role::Status)
                .aria_label(values.clone())
                .flex_shrink_0()
                .child(text!(values)),
        )
}
