use std::{cell::Cell, rc::Rc};

use gpui::{
    AnyElement, Bounds, Context, Div, FocusHandle, FontWeight, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, Pixels, Role, SharedString, Stateful, Toggled, Window,
    accesskit, canvas, div, fill, point, prelude::*, px, rgb, size,
};

use super::Workbench;
use crate::{
    theme::{Chrome, Sky},
    workbench::controls::CommandStops,
    workbench::icon::Icon,
};

/// 分节标题里重置按钮的高度。
pub(super) fn reset_height(sky: Sky) -> Pixels {
    sky.metrics.target().max(px(45.))
}

/// 带重置按钮的分节标题的高度，含上下留白。
pub(super) fn section_header_height(sky: Sky) -> Pixels {
    reset_height(sky) + sky.metrics.gap(8.) + sky.metrics.gap(4.)
}

pub(super) fn section_header(
    id: &'static str,
    title: &'static str,
    trailing: Option<AnyElement>,
    sky: Sky,
) -> Stateful<Div> {
    div()
        .id(id)
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(px(8.))
        .pt(sky.metrics.gap(8.))
        .pb(sky.metrics.gap(4.))
        .child(
            div()
                .id((id, 0usize))
                .role(Role::Heading)
                .aria_level(2)
                .aria_label(title)
                .text_size(crate::theme::type_size(14.))
                .line_height(crate::theme::type_size(20.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(sky.secondary))
                .child(title),
        )
        .when_some(trailing, |el, node| el.child(node))
}

pub(super) const CARD_OUTER_GAP: f32 = 16.;

/// 宽度随所在的列，见 [`super::flow`]。
pub(super) fn setting_card(chrome: Chrome, highlighted: bool) -> Div {
    let sky = chrome.sky;
    div()
        .w_full()
        .mb(sky.metrics.gap(CARD_OUTER_GAP))
        .bg(chrome.card)
        .rounded(px(8.))
        .border_1()
        .border_color(rgb(if highlighted { sky.focus } else { sky.divider }))
}

pub(super) struct FocusScroll<'a> {
    pub reveal: &'a crate::workbench::controls::Reveal,
    pub scroll: &'a gpui::ScrollHandle,
}

pub(super) struct SegmentedSpec<'a> {
    pub id: &'static str,
    pub labels: &'a [String],
    pub selected: usize,
    pub base_order: isize,
}

fn segmented_focus_style(
    sky: Sky,
    active: bool,
    style: gpui::StyleRefinement,
) -> gpui::StyleRefinement {
    let outline = sky.focus_outline(style);
    if !active || sky.high_contrast {
        return outline;
    }
    // Keep a 2px solid gap inside the 2px focus ring so focused+selected stays distinct.
    outline.shadow(vec![
        gpui::BoxShadow::new(px(0.), px(0.), rgb(sky.sheet).into())
            .spread_radius(px(4.))
            .inset(),
    ])
}

pub(super) fn segmented_control(
    spec: SegmentedSpec<'_>,
    actions: &CommandStops,
    follow: FocusScroll<'_>,
    sky: Sky,
    cx: &Context<Workbench>,
    on_select: impl Fn(&mut Workbench, usize, &mut Window, &mut Context<Workbench>) + Clone + 'static,
) -> Stateful<Div> {
    let SegmentedSpec {
        id,
        labels,
        selected,
        base_order,
    } = spec;
    let mut focused = None;
    let items = labels
        .iter()
        .enumerate()
        .map(|(index, label)| {
            let active = index == selected;
            let focus = actions.focus((id, index), base_order + index as isize, cx);
            if follow.reveal.targets(&focus) {
                focused = Some(index);
            }
            let handler = on_select.clone();
            let text_label = label.clone();
            div()
                .id((id, index))
                .accessibility_id(format!("{id}-{index}"))
                .role(Role::RadioButton)
                .aria_label(text_label.clone())
                .aria_toggled(if active {
                    Toggled::True
                } else {
                    Toggled::False
                })
                .track_focus(&focus)
                .flex()
                .items_center()
                .justify_center()
                .flex_shrink_0()
                .min_h(sky.metrics.target().max(px(45.)))
                .min_w(sky.metrics.target().max(px(45.)))
                .px(px(12.))
                .rounded(px(6.))
                .border_2()
                .border_color(rgb(if active { sky.focus } else { sky.control_edge }))
                .when(active, |el| {
                    el.bg(rgb(sky.input_wash))
                        .text_color(rgb(sky.input))
                        .font_weight(FontWeight::SEMIBOLD)
                        .gap(px(4.))
                        .child(Icon::Done.sized(sky.metrics.px(16.)))
                })
                .when(!active, |el| el.bg(rgb(sky.sheet)).text_color(rgb(sky.ink)))
                .hover(move |s| s.bg(rgb(sky.input_wash)).text_color(rgb(sky.input)))
                .active(move |s| s.border_color(rgb(sky.focus)))
                .focus(move |s| segmented_focus_style(sky, active, s))
                .child(text_label)
                .on_click(cx.listener(move |view, _, window, cx| {
                    handler(view, index, window, cx);
                }))
        })
        .collect::<Vec<_>>();
    let row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(4.))
        .children(items);
    div()
        .id((id, 100usize))
        .accessibility_id(format!("{id}-group"))
        .role(Role::RadioGroup)
        .child(crate::workbench::controls::Reveal::child(
            row,
            focused,
            follow.scroll,
        ))
}

pub(super) struct SwitchSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub checked: bool,
    pub enabled: bool,
}

pub(super) fn toggle_switch(
    spec: SwitchSpec,
    focus: &FocusHandle,
    sky: Sky,
    cx: &Context<Workbench>,
    on_toggle: impl Fn(&mut Workbench, bool, &mut Window, &mut Context<Workbench>) + 'static,
) -> impl IntoElement {
    let SwitchSpec {
        id,
        label,
        checked,
        enabled,
    } = spec;
    let track = div()
        .w(sky.metrics.px(40.))
        .h(sky.metrics.px(20.))
        .rounded(px(999.))
        .border_1()
        .border_color(rgb(if checked { sky.focus } else { sky.control_edge }))
        .when(checked, |el| el.bg(rgb(sky.focus)))
        .when(!checked, |el| el.bg(rgb(sky.sheet)))
        .flex()
        .items_center()
        .px(sky.metrics.px(3.))
        .when(checked, |el| el.justify_end())
        .child(
            div()
                .size(sky.metrics.px(12.))
                .rounded(px(999.))
                .bg(rgb(if checked { sky.sheet } else { sky.ink })),
        );
    let control = div()
        .id(id)
        .accessibility_id(id)
        .role(Role::Switch)
        .aria_label(label)
        .aria_toggled(if checked {
            Toggled::True
        } else {
            Toggled::False
        })
        .track_focus(focus)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .min_h(sky.metrics.target().max(px(45.)))
        .min_w(sky.metrics.target().max(px(45.)))
        .px(px(8.))
        .rounded(px(6.))
        .border_2()
        .border_color(gpui::transparent_black())
        .focus(move |s| sky.focus_outline(s))
        .when(enabled, |el| {
            el.hover(move |s| s.bg(rgb(sky.input_wash)))
                .on_click(cx.listener(move |view, _, window, cx| {
                    on_toggle(view, !checked, window, cx);
                }))
        })
        .child(track);
    if enabled {
        control.into_any_element()
    } else {
        crate::workbench::controls::Unavailable::inline_control(control, sky).into_any_element()
    }
}

pub(super) struct SliderSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub value: u8,
    pub min: u8,
    pub max: u8,
    pub enabled: bool,
}

const SLIDER_THUMB_SIZE: f32 = 16.;
const SLIDER_THUMB_BORDER: f32 = 2.;

pub(super) fn slider_thumb_bounds(
    track: Bounds<Pixels>,
    ratio: f32,
    thumb_size: Pixels,
) -> (Bounds<Pixels>, Bounds<Pixels>) {
    let half = thumb_size / 2.;
    let min_x = track.origin.x + half;
    let max_x = (track.origin.x + track.size.width - half).max(min_x);
    let cx = min_x + (max_x - min_x) * ratio.clamp(0., 1.);
    let cy = track.origin.y + track.size.height / 2.;
    let inner_size = (thumb_size - px(SLIDER_THUMB_BORDER * 2.)).max(px(4.));
    let inner_half = inner_size / 2.;
    (
        Bounds::new(point(cx - half, cy - half), size(thumb_size, thumb_size)),
        Bounds::new(
            point(cx - inner_half, cy - inner_half),
            size(inner_size, inner_size),
        ),
    )
}

pub(super) fn slider_control(
    spec: SliderSpec,
    focus: &FocusHandle,
    sky: Sky,
    cx: &Context<Workbench>,
    on_change: impl Fn(&mut Workbench, u8, &mut Window, &mut Context<Workbench>) + Clone + 'static,
) -> impl IntoElement {
    let SliderSpec {
        id,
        label,
        value,
        min,
        max,
        enabled,
    } = spec;
    let clamped = value.clamp(min, max);
    let span = f32::from(max.saturating_sub(min).max(1));
    let ratio = f32::from(clamped.saturating_sub(min)) / span;
    let track_bounds: Rc<Cell<Bounds<Pixels>>> = Rc::new(Cell::new(Bounds::default()));
    let capture = track_bounds.clone();
    let down_bounds = track_bounds.clone();
    let move_bounds = track_bounds;
    let down_cb = on_change.clone();
    let down_focus = focus.clone();
    let move_cb = on_change.clone();
    let key_cb = on_change;

    let value_for_pos =
        move |position: gpui::Point<Pixels>, bounds: Bounds<Pixels>| -> Option<u8> {
            let width = f32::from(bounds.size.width);
            if width <= 1. {
                return None;
            }
            let frac = ((f32::from(position.x) - f32::from(bounds.origin.x)) / width).clamp(0., 1.);
            Some(min + (frac * span).round() as u8)
        };

    let track = div()
        .relative()
        .flex()
        .items_center()
        .flex_1()
        .min_w(px(140.))
        .h(sky.metrics.target())
        .child(
            canvas(
                move |bounds, _, _| {
                    capture.set(bounds);
                },
                |_, _, _, _| (),
            )
            .absolute()
            .inset_0(),
        )
        .child(
            div()
                .relative()
                .w_full()
                .h(sky.metrics.px(6.))
                .rounded(px(999.))
                .bg(rgb(sky.divider))
                .border_1()
                .border_color(rgb(sky.control_edge))
                .child(
                    div()
                        .h_full()
                        .rounded(px(999.))
                        .w(gpui::relative(ratio))
                        .bg(rgb(if enabled { sky.focus } else { sky.secondary })),
                ),
        )
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let thumb_size = sky.metrics.px(SLIDER_THUMB_SIZE);
                    let (outer, inner) = slider_thumb_bounds(bounds, ratio, thumb_size);
                    let border_color = if enabled { sky.focus } else { sky.secondary };
                    window.paint_quad(fill(outer, rgb(border_color)).corner_radii(thumb_size / 2.));
                    window.paint_quad(
                        fill(inner, rgb(sky.sheet)).corner_radii(inner.size.width / 2.),
                    );
                },
            )
            .absolute()
            .inset_0(),
        )
        .when(enabled, |el| {
            el.on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                    window.focus(&down_focus, cx);
                    if let Some(next) = value_for_pos(event.position, down_bounds.get()) {
                        down_cb(view, next, window, cx);
                    }
                }),
            )
            .on_mouse_move(cx.listener(
                move |view, event: &MouseMoveEvent, window, cx| {
                    if event.pressed_button == Some(MouseButton::Left)
                        && let Some(next) = value_for_pos(event.position, move_bounds.get())
                    {
                        move_cb(view, next, window, cx);
                    }
                },
            ))
        });

    let root = div()
        .id(id)
        .accessibility_id(id)
        .role(Role::Slider)
        .aria_label(label)
        .aria_value(format!("{clamped}%"))
        .aria_numeric_value(f64::from(clamped))
        .aria_min_numeric_value(f64::from(min))
        .aria_max_numeric_value(f64::from(max))
        .aria_numeric_value_step(1.)
        .aria_orientation(accesskit::Orientation::Horizontal)
        .track_focus(focus)
        .flex()
        .items_center()
        .gap(sky.metrics.gap(8.))
        .min_h(sky.metrics.target().max(px(45.)))
        .min_w(px(220.))
        .px(px(8.))
        .rounded(px(6.))
        .border_2()
        .border_color(gpui::transparent_black())
        .focus(move |s| sky.focus_outline(s))
        .when(enabled, |el| {
            el.on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                let next = match event.keystroke.key.as_str() {
                    "left" | "down" => clamped.saturating_sub(1).max(min),
                    "right" | "up" => clamped.saturating_add(1).min(max),
                    "pagedown" => clamped.saturating_sub(10).max(min),
                    "pageup" => clamped.saturating_add(10).min(max),
                    "home" => min,
                    "end" => max,
                    _ => return,
                };
                if next != clamped {
                    key_cb(view, next, window, cx);
                }
                cx.stop_propagation();
            }))
        })
        .child(track)
        .child(
            div()
                .min_w(px(44.))
                .text_right()
                .font_family(sky.numbers)
                .child(format!("{clamped}%")),
        );

    if enabled {
        root.into_any_element()
    } else {
        crate::workbench::controls::Unavailable::inline_control(root, sky).into_any_element()
    }
}

/// 显示当前值的按钮，点开浮层挑选。名称与值分别读出，长值只在画面上截断。
pub(super) fn value_button(
    id: &'static str,
    label: &'static str,
    value: String,
    open: bool,
    focus: &FocusHandle,
    sky: Sky,
) -> Stateful<Div> {
    div()
        .id(id)
        .accessibility_id(id)
        .role(Role::Button)
        .aria_label(label)
        .aria_value(value.clone())
        .track_focus(focus)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .min_h(sky.metrics.target().max(px(45.)))
        .min_w(sky.metrics.text(160.))
        .max_w(sky.metrics.text(280.))
        .px(px(12.))
        .rounded(px(6.))
        .border_2()
        .border_color(rgb(sky.control_edge))
        .bg(rgb(sky.sheet))
        .hover(move |s| value_hover_style(sky, s))
        .active(move |s| s.border_color(rgb(sky.focus)))
        .focus(move |s| sky.focus_outline(s))
        .child(div().min_w_0().truncate().child(value))
        .child(if open { Icon::Up } else { Icon::Down }.sized(sky.metrics.px(16.)))
}

/// 字色在排版时写入，底色到绘制时才按命中确定，两者可能差一帧。悬停因此
/// 不改字色，高对比度下也不改底色，只换边框。
pub(super) fn value_hover_style(sky: Sky, style: gpui::StyleRefinement) -> gpui::StyleRefinement {
    if sky.high_contrast {
        style.border_color(rgb(sky.focus))
    } else {
        style.bg(rgb(sky.input_wash))
    }
}

pub(super) struct StepperSpec {
    pub id: &'static str,
    pub dec_label: &'static str,
    pub inc_label: &'static str,
    pub value_number: SharedString,
    pub value_unit: &'static str,
    pub can_dec: bool,
    pub can_inc: bool,
    pub base_order: isize,
}

pub(super) fn stepper_control(
    spec: StepperSpec,
    actions: &CommandStops,
    follow: FocusScroll<'_>,
    sky: Sky,
    cx: &Context<Workbench>,
    on_step: impl Fn(&mut Workbench, i8, &mut Window, &mut Context<Workbench>) + Clone + 'static,
) -> Stateful<Div> {
    let StepperSpec {
        id,
        dec_label,
        inc_label,
        value_number,
        value_unit,
        can_dec,
        can_inc,
        base_order,
    } = spec;
    let mut focused = None;
    let mut make_btn = |suffix: &'static str,
                        slot: usize,
                        child_index: usize,
                        text_symbol: &'static str,
                        label: &'static str,
                        enabled: bool,
                        delta: i8,
                        order: isize| {
        let focus = actions.focus((id, slot), order, cx);
        if follow.reveal.targets(&focus) {
            focused = Some(child_index);
        }
        let handler = on_step.clone();
        let btn: Stateful<Div> = div()
            .id((id, slot))
            .accessibility_id(format!("{id}-{suffix}"))
            .role(Role::Button)
            .aria_label(label)
            .track_focus(&focus)
            .flex()
            .items_center()
            .justify_center()
            .min_w(sky.metrics.target().max(px(45.)))
            .min_h(sky.metrics.target().max(px(45.)))
            .rounded(px(6.))
            .border_2()
            .border_color(rgb(sky.control_edge))
            .bg(rgb(sky.sheet))
            .focus(move |s| sky.focus_outline(s))
            .child(text_symbol)
            .when(enabled, |el| {
                el.hover(move |s| s.bg(rgb(sky.input_wash)).text_color(rgb(sky.input)))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        handler(view, delta, window, cx);
                    }))
            });
        if enabled {
            btn.into_any_element()
        } else {
            crate::workbench::controls::Unavailable::inline_control(btn, sky).into_any_element()
        }
    };
    let dec = make_btn("dec", 0, 0, "−", dec_label, can_dec, -1, base_order);
    let inc = make_btn("inc", 1, 2, "+", inc_label, can_inc, 1, base_order + 1);
    let inner = div()
        .flex()
        .items_center()
        .gap(sky.metrics.px(8.))
        .child(dec)
        .child(
            div()
                .min_w(sky.metrics.px(56.))
                .flex()
                .items_baseline()
                .justify_center()
                .gap(sky.metrics.px(4.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(div().font_family(sky.numbers).child(value_number))
                .child(value_unit),
        )
        .child(inc);
    div()
        .id(id)
        .accessibility_id(id)
        .child(crate::workbench::controls::Reveal::child(
            inner,
            focused,
            follow.scroll,
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_thumb_stays_centered_and_inside_track_at_extremes() {
        let track = Bounds::new(point(px(10.), px(20.)), size(px(160.), px(44.)));
        for (thumb_size, expected_inner, centers) in [
            (16., 12., [(0., 18.), (0.5, 90.), (1., 162.)]),
            (24., 20., [(0., 22.), (0.5, 90.), (1., 158.)]),
        ] {
            let half = px(thumb_size / 2.);
            for (ratio, expected_cx) in centers {
                let (outer, inner) = slider_thumb_bounds(track, ratio, px(thumb_size));
                assert_eq!(outer.size, size(px(thumb_size), px(thumb_size)));
                assert_eq!(inner.size, size(px(expected_inner), px(expected_inner)));
                assert_eq!(outer.origin.x + half, px(expected_cx));
                assert_eq!(outer.origin.y + half, px(42.));
                assert!(outer.origin.x >= track.origin.x);
                assert!(outer.origin.x + outer.size.width <= track.origin.x + track.size.width);
                assert_eq!(inner.origin.x - outer.origin.x, px(2.));
                assert_eq!(inner.origin.y - outer.origin.y, px(2.));
            }
        }
    }

    fn contrast_ratio(fg: u32, bg: u32) -> f64 {
        fn luminance(hex: u32) -> f64 {
            let channel = |shift: u32| {
                let s = ((hex >> shift) & 0xff) as f64 / 255.0;
                if s <= 0.04045 {
                    s / 12.92
                } else {
                    ((s + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
        }
        let (a, b) = (luminance(fg), luminance(bg));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn slider_thumb_border_meets_non_text_contrast() {
        for (light, oled) in [(true, false), (false, false), (false, true)] {
            let sky = Sky::new(light, oled, None);
            for border in [sky.focus, sky.secondary] {
                let contrast = contrast_ratio(border, sky.sheet);
                assert!(
                    contrast >= 3.0,
                    "thumb border {border:#08x} on {:#08x} contrast {contrast:.4} < 3.0 (light={light}, oled={oled})",
                    sky.sheet
                );
            }
        }
    }

    #[test]
    fn card_outer_gap_exceeds_inner_padding_and_gap() {
        const { assert!(CARD_OUTER_GAP > 12.) };
    }

    #[test]
    fn segmented_focus_separates_ring_only_on_active_standard_option() {
        for light in [true, false] {
            let sky = Sky::new(light, false, None);
            let active = segmented_focus_style(sky, true, gpui::StyleRefinement::default());
            let backing = active.box_shadow.expect("active focus separation");
            assert!(backing.iter().any(|s| s.inset && s.spread_radius >= px(4.)));
            assert_eq!(active.border_color, Some(rgb(sky.focus).into()));
            let inactive = segmented_focus_style(sky, false, gpui::StyleRefinement::default());
            assert!(inactive.box_shadow.is_none());
        }
        let hc = Sky::new(
            false,
            false,
            Some(crate::platform::Contrast {
                background: 0,
                text: 0xffffff,
                highlight: 0xffffff,
                selected_text: 0,
            }),
        );
        let hc_active = segmented_focus_style(hc, true, gpui::StyleRefinement::default());
        assert_eq!(hc_active.border_style, Some(gpui::BorderStyle::Dashed));
        assert_eq!(hc_active.box_shadow.unwrap().len(), 1);
    }
}
