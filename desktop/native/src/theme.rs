mod reading;
pub(crate) use reading::{LocalFonts, Metrics, body_font, number_family, type_size};

use crate::platform::Contrast;
use gpui::{Background, BoxShadow, StyleRefinement, Styled, checkerboard, pattern_slash, px, rgb};

#[derive(Clone, Copy)]
pub struct Sky {
    pub(crate) metrics: Metrics,
    pub(crate) numbers: &'static str,
    pub high_contrast: bool,
    pub rail: u32,
    pub sheet: u32,
    pub ink: u32,
    pub secondary: u32,
    chrome_secondary: u32,
    neutral: u32,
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

#[derive(Clone, Copy)]
pub(crate) struct Chrome {
    pub sky: Sky,
    pub root: gpui::Rgba,
    pub label: gpui::Rgba,
    pub secondary: u32,
}

impl Chrome {
    pub(crate) fn highlighted(self) -> (u32, u32) {
        (self.sky.input, self.sky.input_wash)
    }

    pub(crate) fn pressed(self) -> (u32, u32) {
        (self.sky.ink, self.sky.sheet)
    }
}

impl Sky {
    // Open space shows the system backdrop directly. Only ink and controls
    // get local contrast protection, including their keyboard focus border.
    pub(crate) fn chrome(self, mica: bool) -> Chrome {
        let mica = mica && !self.high_contrast;
        Chrome {
            sky: self,
            root: rgb(self.rail).opacity(if mica { 0. } else { 1. }),
            label: if mica {
                rgb(self.neutral).opacity(0.82)
            } else {
                rgb(self.rail)
            },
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

    /// The overview key and plot share all three shapes, even in colour.
    pub(crate) fn overview_marks(self) -> [ChartMark; 3] {
        [
            ChartMark::solid(self.ink),
            ChartMark {
                ink: self.input_mark().ink,
                pattern: Pattern::Stripes,
            },
            ChartMark {
                ink: self.output_mark().ink,
                pattern: Pattern::Checks,
            },
        ]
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
        let metrics = Metrics::default();
        let numbers = "Consolas";
        if let Some(c) = system {
            return Self {
                metrics,
                numbers,
                high_contrast: true,
                rail: c.background,
                sheet: c.background,
                ink: c.text,
                secondary: c.text,
                chrome_secondary: c.text,
                neutral: c.background,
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
                metrics,
                numbers,
                high_contrast: false,
                rail: 0xf3f8fc,
                sheet: 0xffffff,
                ink: 0x24303a,
                secondary: 0x5c6b76,
                chrome_secondary: 0x364958,
                neutral: 0xf3f3f3,
                divider: 0xdae4ec,
                focus: 0x1f6cb0,
                input: 0x1f6cb0,
                input_wash: 0xebf5ff,
                output: 0x317a45,
                output_wash: 0xebf8ec,
            }
        } else {
            Self {
                metrics,
                numbers,
                high_contrast: false,
                rail: 0x121a22,
                sheet: 0x18212b,
                ink: 0xe7edf3,
                secondary: 0xa3afbd,
                chrome_secondary: 0xcbd6e1,
                neutral: 0x202020,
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
    fn compact_marker_icons_and_pressed_text_stay_visible_with_two_system_colours() {
        for (background, text) in [(0, 0xffffff), (0xffffff, 0)] {
            let chrome = two_colour_palette(background, text).chrome(true);
            assert_eq!(chrome.root.a, 1.);
            assert_eq!(chrome.label.a, 1.);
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
    fn clear_shell_protects_ink_focus_and_icons_against_both_extremes() {
        let sky = Sky::new(true, None);
        let old = over(rgb(sky.rail).opacity(0.94), 0);
        assert_eq!(old, 0xe4e9ed);
        let failed = ratio(rgb(sky.secondary), old);
        assert!(
            failed > 4.495 && failed < 4.5,
            "missed old rail regression {failed}"
        );

        for light in [false, true] {
            let p = Sky::new(light, None);
            for mica in [false, true] {
                let chrome = p.chrome(mica);
                assert_eq!(chrome.root.a, if mica { 0. } else { 1. });
                for backdrop in [0, 0xffffff] {
                    let field = over(chrome.root, backdrop);
                    let label = over(chrome.label, field);
                    for (ink, bg, target) in [
                        (p.ink, label, 4.5),
                        (chrome.secondary, label, 4.5),
                        (p.focus, label, 3.),
                        (p.input, p.input_wash, 4.5),
                        (p.input_wash, p.input, 4.5),
                        (p.focus, p.input_wash, 3.),
                    ] {
                        let actual = ratio(rgb(ink), bg);
                        assert!(actual >= target, "{ink:06x} on {bg:06x}: {actual}");
                    }
                }
            }
        }
    }
}
