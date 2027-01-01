mod reading;
pub(crate) use reading::{
    LocalFonts, Metrics, body_font, enumerate_number_fonts, resolve_number_family, type_size,
};

use crate::platform::{Contrast, EffectiveMaterial};
use gpui::{Background, BoxShadow, Styled, checkerboard, pattern_slash, px, rgb};

#[derive(Clone, Copy)]
pub struct Sky {
    pub(crate) metrics: Metrics,
    pub(crate) numbers: &'static str,
    pub high_contrast: bool,
    pub oled: bool,
    pub light: bool,
    pub rail: u32,
    pub sheet: u32,
    pub card: u32,
    pub ink: u32,
    pub secondary: u32,
    chrome_secondary: u32,
    neutral: u32,
    pub divider: u32,
    pub control_edge: u32,
    pub focus: u32,
    // These colours are paired with their washes, not the plot surface.
    pub input: u32,
    pub input_wash: u32,
    pub output: u32,
    pub output_wash: u32,
    /// Cache and other in a chart. It has no wash and never colours text.
    pub cache: u32,
}

#[derive(Clone, Copy)]
pub(crate) struct ChartMark {
    pub ink: u32,
    pattern: Pattern,
}

#[derive(Clone, Copy)]
enum Pattern {
    Solid,
    Stripes,
    Checks,
}

impl ChartMark {
    pub fn solid(ink: u32) -> Self {
        Self {
            ink,
            pattern: Pattern::Solid,
        }
    }

    pub fn fill(self) -> Background {
        match self.pattern {
            Pattern::Solid => rgb(self.ink).into(),
            Pattern::Stripes => pattern_slash(rgb(self.ink), 4., 4.),
            Pattern::Checks => checkerboard(rgb(self.ink), 2.),
        }
    }
}

pub(crate) struct DayBar {
    pub background: u32,
    pub fill: u32,
    pub marker: Option<u32>,
}

#[derive(Clone, Copy)]
pub(crate) struct Chrome {
    pub sky: Sky,
    pub root: gpui::Rgba,
    pub strip: gpui::Rgba,
    pub content: gpui::Rgba,
    pub card: gpui::Rgba,
    pub hover_wash: gpui::Rgba,
    pub press_wash: gpui::Rgba,
    pub selected_wash: gpui::Rgba,
    pub secondary: u32,
}

fn piecewise(wash: u8, min: f32, mid: f32, max: f32) -> f32 {
    let w = f32::from(wash.min(100));
    if w <= 50. {
        min + (mid - min) * (w / 50.)
    } else {
        mid + (max - mid) * ((w - 50.) / 50.)
    }
}

impl Chrome {
    pub(crate) fn highlighted(self) -> (u32, u32) {
        (self.sky.input, self.sky.input_wash)
    }

    #[cfg(test)]
    pub(crate) fn pressed(self) -> (u32, u32) {
        (self.sky.ink, self.sky.sheet)
    }
}

impl Sky {
    // Coordinate title bar, rail, header, and the flush main reading surface
    // under one continuous asymmetric Surface Wash curve with zero local 0.82 patches.
    pub(crate) fn chrome(self, effective: EffectiveMaterial, surface_wash: u8) -> Chrome {
        let translucent =
            !self.high_contrast && !self.oled && effective != EffectiveMaterial::Solid;
        if !translucent {
            return Chrome {
                sky: self,
                root: rgb(self.rail).opacity(1.),
                strip: rgb(self.rail).opacity(1.),
                content: rgb(self.sheet).opacity(1.),
                card: rgb(self.card).opacity(1.),
                hover_wash: rgb(self.input_wash).opacity(1.),
                press_wash: rgb(self.sheet).opacity(1.),
                selected_wash: rgb(self.input_wash).opacity(1.),
                secondary: self.chrome_secondary,
            };
        }
        let acrylic = effective == EffectiveMaterial::Acrylic;
        let (strip_tint, strip_a, content_a, card_a, hover_wash, press_wash) = if self.light {
            let (strip_a, content_a, card_a) = if acrylic {
                (
                    piecewise(surface_wash, 0.84, 0.88, 0.94),
                    piecewise(surface_wash, 0.90, 0.93, 0.97),
                    piecewise(surface_wash, 0.92, 0.95, 0.98),
                )
            } else {
                (
                    piecewise(surface_wash, 0.78, 0.82, 0.90),
                    piecewise(surface_wash, 0.86, 0.90, 0.96),
                    piecewise(surface_wash, 0.88, 0.92, 0.97),
                )
            };
            (
                0xf7f8fa,
                strip_a,
                content_a,
                card_a,
                rgb(0x24303a).opacity(0.06),
                rgb(0x24303a).opacity(0.10),
            )
        } else {
            let (strip_a, content_a, card_a) = if acrylic {
                (
                    piecewise(surface_wash, 0.80, 0.86, 0.92),
                    piecewise(surface_wash, 0.90, 0.93, 0.96),
                    piecewise(surface_wash, 0.93, 0.95, 0.98),
                )
            } else {
                (
                    piecewise(surface_wash, 0.76, 0.80, 0.90),
                    piecewise(surface_wash, 0.88, 0.91, 0.96),
                    piecewise(surface_wash, 0.92, 0.94, 0.98),
                )
            };
            (
                self.neutral,
                strip_a,
                content_a,
                card_a,
                rgb(0xffffff).opacity(0.07),
                rgb(0xffffff).opacity(0.11),
            )
        };
        Chrome {
            sky: self,
            root: rgb(self.rail).opacity(0.),
            strip: rgb(strip_tint).opacity(strip_a),
            content: rgb(self.sheet).opacity(content_a),
            card: rgb(self.card).opacity(card_a),
            hover_wash,
            press_wash,
            selected_wash: rgb(self.input_wash).opacity(0.92),
            secondary: self.chrome_secondary,
        }
    }

    pub(crate) fn input_mark(self) -> ChartMark {
        if self.high_contrast {
            ChartMark {
                ink: self.ink,
                pattern: Pattern::Stripes,
            }
        } else {
            ChartMark::solid(self.input)
        }
    }

    pub(crate) fn output_mark(self) -> ChartMark {
        if self.high_contrast {
            ChartMark {
                ink: self.ink,
                pattern: Pattern::Checks,
            }
        } else {
            ChartMark::solid(self.output)
        }
    }

    /// Cache and other, input and output, from the baseline up. The key and
    /// the plot share them.
    pub(crate) fn stack_marks(self) -> [ChartMark; 3] {
        [
            ChartMark::solid(self.cache),
            self.input_mark(),
            self.output_mark(),
        ]
    }

    pub(crate) fn focus_outline<S: Styled>(self, style: S) -> S {
        let style = style.border_color(rgb(self.focus));
        if !self.high_contrast {
            return style;
        }
        // The 2 px dashes distinguish focus from an idle solid border. Back
        // them with the window colour even when a selection fills the control.
        style.border_dashed().shadow(vec![
            BoxShadow::new(px(0.), px(0.), rgb(self.sheet).into())
                .spread_radius(px(4.))
                .inset(),
        ])
    }

    pub(crate) fn day_bar(self, selected: bool) -> DayBar {
        DayBar {
            background: if selected { self.rail } else { self.sheet },
            fill: if selected { self.focus } else { self.secondary },
            marker: selected.then_some(self.focus),
        }
    }

    pub fn new(light: bool, oled: bool, system: Option<Contrast>) -> Self {
        let metrics = Metrics::default();
        let numbers = "Consolas";
        // High Contrast ALWAYS wins over OLED and standard palettes.
        if let Some(c) = system {
            return Self {
                metrics,
                numbers,
                high_contrast: true,
                oled: false,
                light: false,
                rail: c.background,
                sheet: c.background,
                card: c.background,
                ink: c.text,
                secondary: c.text,
                chrome_secondary: c.text,
                neutral: c.background,
                divider: c.text,
                control_edge: c.text,
                focus: c.text,
                input: c.selected_text,
                input_wash: c.highlight,
                output: c.text,
                output_wash: c.background,
                cache: c.text,
            };
        }
        if oled {
            return Self {
                metrics,
                numbers,
                high_contrast: false,
                oled: true,
                light: false,
                rail: 0x000000,
                sheet: 0x000000,
                card: 0x0d0d0d,
                ink: 0xf0f4f8,
                secondary: 0xa3afbd,
                chrome_secondary: 0xcbd6e1,
                neutral: 0x000000,
                divider: 0x262626,
                control_edge: 0x7e8a96,
                focus: 0x82c0ff,
                input: 0x82c0ff,
                input_wash: 0x162433,
                output: 0x7cd18f,
                output_wash: 0x14291a,
                cache: 0x71859a,
            };
        }
        if light {
            Self {
                metrics,
                numbers,
                high_contrast: false,
                oled: false,
                light: true,
                rail: 0xf3f3f3,
                sheet: 0xffffff,
                card: 0xfafafa,
                ink: 0x24303a,
                secondary: 0x52616b,
                chrome_secondary: 0x2e3b46,
                neutral: 0xf3f3f3,
                divider: 0xdde2e7,
                control_edge: 0x6c7a86,
                focus: 0x1f6cb0,
                input: 0x1f6cb0,
                input_wash: 0xebf5ff,
                output: 0x317a45,
                output_wash: 0xebf8ec,
                cache: 0x768a9d,
            }
        } else {
            Self {
                metrics,
                numbers,
                high_contrast: false,
                oled: false,
                light: false,
                rail: 0x202020,
                sheet: 0x242424,
                card: 0x2c2c2c,
                ink: 0xe7edf3,
                secondary: 0xa3afbd,
                chrome_secondary: 0xcbd6e1,
                neutral: 0x202020,
                divider: 0x3a3d42,
                control_edge: 0x7e8a96,
                focus: 0x82c0ff,
                input: 0x82c0ff,
                input_wash: 0x233242,
                output: 0x7cd18f,
                output_wash: 0x233527,
                cache: 0x71859a,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(rgb: u32) -> f64 {
        let linear = |offset| {
            let x = f64::from((rgb >> offset) & 255u32) / 255.;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        };
        linear(16) * 0.2126 + linear(8) * 0.7152 + linear(0) * 0.0722
    }

    fn two_colour_palette(background: u32, text: u32) -> Sky {
        Sky::new(
            false,
            false,
            Some(Contrast {
                background,
                text,
                highlight: text,
                selected_text: background,
            }),
        )
    }

    #[test]
    fn compact_marker_icons_and_pressed_text_stay_visible_with_two_system_colours() {
        for (background, text) in [(0, 0xffffff), (0xffffff, 0)] {
            let chrome = two_colour_palette(background, text).chrome(EffectiveMaterial::Mica, 50);
            assert_eq!(chrome.root.a, 1.);
            assert_eq!(chrome.strip.a, 1.);
            assert_eq!(chrome.content.a, 1.);
            assert_eq!(chrome.card.a, 1.);
            for (ink, surface) in [chrome.highlighted(), chrome.pressed()] {
                let (a, b) = (luminance(ink), luminance(surface));
                assert!(
                    (a.max(b) + 0.05) / (a.min(b) + 0.05) >= 4.5,
                    "{ink:06x} on {surface:06x}"
                );
            }
        }
    }

    #[test]
    fn oled_yields_to_both_high_contrast_polarities_and_restores_on_exit() {
        for (background, text) in [(0, 0xffffff), (0xffffff, 0)] {
            let hc = Sky::new(
                false,
                true,
                Some(Contrast {
                    background,
                    text,
                    highlight: text,
                    selected_text: background,
                }),
            );
            assert!(hc.high_contrast && !hc.oled);
            assert_eq!(hc.sheet, background);
            assert_eq!(hc.ink, text);
            let chrome = hc.chrome(EffectiveMaterial::Acrylic, 0);
            assert_eq!(chrome.root.a, 1.);
            assert_eq!(chrome.strip.a, 1.);
            assert_eq!(chrome.content.a, 1.);
        }
        let restored = Sky::new(false, true, None);
        assert!(restored.oled && !restored.high_contrast);
        assert_eq!(restored.rail, 0x000000);
        assert_eq!(restored.sheet, 0x000000);
        let chrome = restored.chrome(EffectiveMaterial::Acrylic, 0);
        assert_eq!(chrome.root.a, 1.);
        assert_eq!(chrome.strip.a, 1.);
        assert_eq!(chrome.content.a, 1.);
        assert_eq!(chrome.card.a, 1.);
    }

    #[test]
    fn two_colour_charts_distinguish_series_without_reversing_the_selection_wash() {
        for (background, text) in [(0, 0xffffff), (0xffffff, 0)] {
            let sky = two_colour_palette(background, text);
            assert_eq!((sky.input, sky.input_wash), (background, text));
            let input = sky.input_mark();
            let output = sky.output_mark();
            for mark in [input, output] {
                for surface in [sky.sheet, sky.rail] {
                    let (a, b) = (luminance(mark.ink), luminance(surface));
                    assert!((a.max(b) + 0.05) / (a.min(b) + 0.05) >= 3.);
                }
                assert_ne!(mark.fill(), gpui::solid_background(rgb(sky.ink)));
            }
            assert_ne!(input.fill(), output.fill());
        }
    }

    #[test]
    fn stacked_marks_are_solid_colours_and_keep_patterns_only_in_high_contrast() {
        for (light, oled, cache) in [
            (true, false, 0x768a9d),
            (false, false, 0x71859a),
            (false, true, 0x71859a),
        ] {
            let sky = Sky::new(light, oled, None);
            let marks = sky.stack_marks();
            assert_eq!(marks[0].ink, cache);
            for mark in marks {
                assert_eq!(mark.fill(), gpui::solid_background(rgb(mark.ink)));
                assert_ne!(mark.ink, sky.ink);
                // The selected period sits on the rail colour.
                for surface in [sky.sheet, sky.rail] {
                    let actual = ratio(rgb(mark.ink), surface);
                    assert!(actual >= 3., "{:06x} on {surface:06x}: {actual}", mark.ink);
                }
            }
        }
        for (background, text) in [(0, 0xffffff), (0xffffff, 0)] {
            let marks = two_colour_palette(background, text).stack_marks();
            for mark in marks {
                assert!(ratio(rgb(mark.ink), background) >= 3.);
            }
            assert_eq!(marks[0].fill(), gpui::solid_background(rgb(text)));
            assert_ne!(marks[0].fill(), marks[1].fill());
            assert_ne!(marks[1].fill(), marks[2].fill());
            assert_ne!(marks[0].fill(), marks[2].fill());
        }
    }

    #[test]
    fn system_focus_has_a_distinct_edge_on_both_fields_and_selected_controls() {
        for (background, text) in [(0, 0xffffff), (0xffffff, 0)] {
            let sky = two_colour_palette(background, text);
            let idle = gpui::StyleRefinement::default()
                .border_2()
                .border_color(rgb(sky.secondary));
            let focused = sky.focus_outline(idle);
            assert_eq!(focused.border_style, Some(gpui::BorderStyle::Dashed));
            let backing = focused.box_shadow.unwrap();
            let edge = backing.iter().find(|s| s.inset).expect("focus backing");
            assert!(edge.spread_radius >= px(2.));
            assert_eq!(edge.color, gpui::Hsla::from(rgb(background)));
            assert_eq!(focused.border_color, Some(rgb(text).into()));
        }
    }

    #[test]
    fn selected_day_has_a_visible_marker_even_with_only_two_system_colours() {
        for (background, text) in [(0, 0xffffff), (0xffffff, 0)] {
            let palette = two_colour_palette(background, text);
            let plain = palette.day_bar(false);
            let selected = palette.day_bar(true);
            assert!(plain.marker.is_none());
            let marker = luminance(selected.marker.expect("selected date marker"));
            let surface = luminance(selected.background);
            assert!((marker.max(surface) + 0.05) / (marker.min(surface) + 0.05) >= 3.);
        }
    }

    #[test]
    fn small_text_and_keyboard_outlines_are_legible_on_each_opaque_surface() {
        for (light, oled) in [(false, false), (true, false), (false, true)] {
            let p = Sky::new(light, oled, None);
            for (fg, bg, required) in [
                (p.ink, p.sheet, 4.5),
                (p.secondary, p.sheet, 4.5),
                (p.ink, p.card, 4.5),
                (p.secondary, p.card, 4.5),
                (p.input, p.input_wash, 4.5),
                (p.output, p.output_wash, 4.5),
                (p.input, p.sheet, 4.5),
                (p.input_mark().ink, p.sheet, 3.),
                (p.output_mark().ink, p.sheet, 3.),
                (p.input_mark().ink, p.rail, 3.),
                (p.output_mark().ink, p.rail, 3.),
                (p.ink, p.rail, 4.5),
                (p.secondary, p.rail, 4.5),
                (p.focus, p.sheet, 3.),
                (p.focus, p.rail, 3.),
                (p.focus, p.card, 3.),
                (p.focus, p.input_wash, 3.),
                (p.control_edge, p.sheet, 3.),
                (p.control_edge, p.card, 3.),
            ] {
                let (a, b) = (luminance(fg), luminance(bg));
                let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(
                    ratio >= required,
                    "light={light} oled={oled} {fg:06x} on {bg:06x}: {ratio}"
                );
            }
        }
    }

    // Compose in display space and quantize to the actual 8-bit render
    // target. Only pixel channels are rounded, never the contrast ratio.
    fn over(fg: gpui::Rgba, bg: u32) -> u32 {
        let mut rgb = 0;
        for (value, shift) in [(fg.r, 16), (fg.g, 8), (fg.b, 0)] {
            let base = ((bg >> shift) & 255u32) as f32;
            rgb |= ((value * 255. * fg.a + base * (1. - fg.a)).round() as u32) << shift;
        }
        rgb
    }

    fn ratio(ink: gpui::Rgba, surface: u32) -> f64 {
        let foreground = luminance(over(ink, surface));
        let background = luminance(surface);
        (foreground.max(background) + 0.05) / (foreground.min(background) + 0.05)
    }

    #[test]
    fn continuous_surface_wash_protects_both_chains_across_slider_and_extremes() {
        for (light, oled) in [(false, false), (true, false), (false, true)] {
            let p = Sky::new(light, oled, None);
            for material in [
                EffectiveMaterial::Mica,
                EffectiveMaterial::MicaAlt,
                EffectiveMaterial::Acrylic,
                EffectiveMaterial::Solid,
            ] {
                for wash in [0u8, 50, 100] {
                    let chrome = p.chrome(material, wash);
                    let opaque = oled || material == EffectiveMaterial::Solid;
                    assert_eq!(chrome.root.a, if opaque { 1. } else { 0. });
                    if opaque {
                        assert_eq!(chrome.strip.a, 1.);
                        assert_eq!(chrome.content.a, 1.);
                        assert_eq!(chrome.card.a, 1.);
                    } else if material == EffectiveMaterial::Acrylic {
                        assert!(chrome.strip.a >= if light { 0.84 } else { 0.80 });
                    }
                    for backdrop in [0x000000u32, 0xffffffu32] {
                        let field = over(chrome.root, backdrop);
                        let strip = over(chrome.strip, field);
                        let hovered = over(chrome.hover_wash, strip);
                        let pressed = over(chrome.press_wash, strip);
                        let selected = over(chrome.selected_wash, strip);
                        let content = over(chrome.content, field);
                        let card = over(chrome.card, field);
                        for (ink, bg, target, label) in [
                            (p.ink, strip, 4.5, "ink/strip"),
                            (chrome.secondary, strip, 4.5, "sec/strip"),
                            (p.focus, strip, 3., "focus/strip"),
                            (p.ink, hovered, 4.5, "ink/hover"),
                            (p.ink, pressed, 4.5, "ink/press"),
                            (p.input, selected, 4.5, "input/selected"),
                            (p.focus, selected, 3., "focus/selected"),
                            (p.ink, content, 4.5, "ink/content"),
                            (p.secondary, content, 4.5, "sec/content"),
                            (p.focus, content, 3., "focus/content"),
                            (p.control_edge, content, 3., "edge/content"),
                            (p.ink, card, 4.5, "ink/card"),
                            (p.secondary, card, 4.5, "sec/card"),
                            (p.control_edge, card, 3., "edge/card"),
                            (p.input, p.input_wash, 4.5, "input/wash"),
                            (p.input_wash, p.input, 4.5, "wash/input"),
                        ] {
                            let actual = ratio(rgb(ink), bg);
                            assert!(
                                actual >= target,
                                "{label} light={light} oled={oled} {material:?} wash={wash} bg={backdrop:06x}: {ink:06x} on {bg:06x} = {actual}"
                            );
                        }
                    }
                }
            }
        }
    }
}
