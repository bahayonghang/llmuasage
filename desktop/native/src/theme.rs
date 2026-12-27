use crate::platform::Contrast;
use gpui::{Font, FontFallbacks, font};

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
    pub rail: u32,
    pub sheet: u32,
    pub ink: u32,
    pub secondary: u32,
    pub divider: u32,
    pub focus: u32,
    pub input: u32,
    pub input_wash: u32,
    pub output: u32,
    pub output_wash: u32,
}

pub(crate) struct DayBar {
    pub background: u32,
    pub fill: u32,
    pub marker: Option<u32>,
}

impl Sky {
    pub const MICA_TINT: f32 = 0.96;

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

    #[test]
    fn selected_day_has_a_visible_marker_even_with_only_two_system_colours() {
        for (background, text) in [(0, 0xffffff), (0xffffff, 0)] {
            let palette = Sky::new(
                false,
                Some(Contrast {
                    background,
                    text,
                    highlight: text,
                    selected_text: background,
                }),
            );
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
