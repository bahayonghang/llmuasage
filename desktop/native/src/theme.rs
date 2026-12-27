use crate::platform::Contrast;
use gpui::{
    Background, BoxShadow, Font, FontFallbacks, StyleRefinement, Styled, checkerboard, font,
    pattern_slash, px, rgb,
};

pub fn body_font() -> Font {
    let mut body = font("Segoe UI");
    body.fallbacks = Some(FontFallbacks::from_fonts(vec![
        "Microsoft YaHei UI".into(),
        "Segoe UI Symbol".into(),
    ]));
    body
}

#[derive(Clone, Copy)]
pub struct Sky {
    pub high_contrast: bool,
    pub rail: u32,
    pub sheet: u32,
    pub ink: u32,
    pub secondary: u32,
    pub divider: u32,
    pub focus: u32,
    // These colours are paired with their washes, not the plot surface.
    pub input: u32,
    pub input_wash: u32,
    pub output: u32,
    pub output_wash: u32,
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

impl Sky {
    pub const MICA_TINT: f32 = 0.96;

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

    pub(crate) fn focus_outline(self, style: StyleRefinement) -> StyleRefinement {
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

    pub fn new(light: bool, system: Option<Contrast>) -> Self {
        if let Some(c) = system {
            return Self {
                high_contrast: true,
                rail: c.background,
                sheet: c.background,
                ink: c.text,
                secondary: c.text,
                divider: c.text,
                focus: c.text,
                input: c.selected_text,
                input_wash: c.highlight,
                output: c.text,
                output_wash: c.background,
            };
        }
        if light {
            Self {
                high_contrast: false,
                rail: 0xf3f8fc,
                sheet: 0xffffff,
                ink: 0x24303a,
                secondary: 0x5c6b76,
                divider: 0xdae4ec,
                focus: 0x1f6cb0,
                input: 0x1f6cb0,
                input_wash: 0xebf5ff,
                output: 0x317a45,
                output_wash: 0xebf8ec,
            }
        } else {
            Self {
                high_contrast: false,
                rail: 0x121a22,
                sheet: 0x18212b,
                ink: 0xe7edf3,
                secondary: 0xa3afbd,
                divider: 0x314050,
                focus: 0x82c0ff,
                input: 0x82c0ff,
                input_wash: 0x233242,
                output: 0x7cd18f,
                output_wash: 0x233527,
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
            Some(Contrast {
                background,
                text,
                highlight: text,
                selected_text: background,
            }),
        )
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
    fn system_focus_has_a_distinct_edge_on_both_fields_and_selected_controls() {
        for (background, text) in [(0, 0xffffff), (0xffffff, 0)] {
            let sky = two_colour_palette(background, text);
            let idle = StyleRefinement::default()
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
        for light in [false, true] {
            let p = Sky::new(light, None);
            // Mica can be backed by either end of the luminance range.
            let rail = [16, 8, 0].into_iter().fold(0u32, |rgb, shift| {
                let channel = ((p.rail >> shift) & 255u32) as f32;
                let backdrop = if light { 0. } else { 255. };
                let mixed = channel * Sky::MICA_TINT + backdrop * (1. - Sky::MICA_TINT);
                rgb | ((mixed.round() as u32) << shift)
            });
            for (fg, bg, required) in [
                (p.ink, p.sheet, 4.5),
                (p.secondary, p.sheet, 4.5),
                (p.input, p.input_wash, 4.5),
                (p.output, p.output_wash, 4.5),
                (p.input, p.sheet, 4.5),
                (p.input_mark().ink, p.sheet, 3.),
                (p.output_mark().ink, p.sheet, 3.),
                (p.input_mark().ink, p.rail, 3.),
                (p.output_mark().ink, p.rail, 3.),
                (p.ink, p.rail, 4.5),
                (p.secondary, p.rail, 4.5),
                (p.secondary, rail, 4.5),
                (p.focus, rail, 3.0),
                (p.focus, p.sheet, 3.),
                (p.focus, p.rail, 3.),
                (p.focus, p.input_wash, 3.),
            ] {
                let (a, b) = (luminance(fg), luminance(bg));
                let ratio = (a.max(b) + 0.05) / (a.min(b) + 0.05);
                assert!(ratio >= required, "{fg:06x} on {bg:06x}: {ratio}");
            }
        }
    }
}
