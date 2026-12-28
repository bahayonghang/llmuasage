//! GPUI consumes logical pixels. The Windows backend alone owns monitor DPI.
use std::sync::Arc;

use gpui::{Font, FontFallbacks, FontFeatures, Pixels, Rems, TextSystem, font, px, rems};

use crate::prefs::{Density, Reading};
use windows::{
    Win32::Graphics::DirectWrite::{
        DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_WEIGHT_NORMAL, DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection,
    },
    core::{BOOL, HSTRING},
};

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Metrics {
    scale: f32,
    type_ratio: f32,
    density: Density,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            scale: 1.,
            type_ratio: 1.,
            density: Density::Standard,
        }
    }
}

impl Reading {
    pub(crate) fn metrics(&self) -> Metrics {
        let scale = f32::from(self.ui_scale) / 100.;
        Metrics {
            scale,
            type_ratio: f32::from(self.text_size) * scale / 14.,
            density: self.density,
        }
    }
}

/// Type roles use the same rem basis as the root, including inherited leading.
pub(crate) fn type_size(base: f32) -> Rems {
    rems(base / 16.)
}

impl Metrics {
    pub(crate) fn text(self, base: f32) -> Pixels {
        px(base * self.type_ratio)
    }

    pub(crate) fn px(self, base: f32) -> Pixels {
        px(base * self.scale)
    }

    pub(crate) fn gap(self, base: f32) -> Pixels {
        self.px(base
            * match self.density {
                Density::Compact => 0.75,
                Density::Standard => 1.,
                Density::Relaxed => 1.25,
            })
        .round()
    }

    pub(crate) fn target(self) -> Pixels {
        self.px(44.).max(px(44.)).max(self.text(24.) + self.px(8.))
    }

    pub(crate) fn row(self) -> Pixels {
        (self.px(24.) + self.gap(24.)).max(self.target())
    }

    pub(crate) fn narrow(self, width: Pixels) -> bool {
        width <= px(760.).max(self.text(760.)).max(self.px(760.))
    }

    pub(crate) fn rail(self, folded: bool) -> Pixels {
        if folded {
            self.px(56.).max(self.target() + self.px(8.) + px(2.))
        } else {
            self.px(232.).max(self.text(232.))
        }
    }
}

fn resolves(system: &TextSystem, family: &str) -> Option<gpui::FontId> {
    let id = system.resolve_font(&font(family.to_owned()));
    system
        .get_font_for_id(id)
        .filter(|face| face.family.as_ref().eq_ignore_ascii_case(family))
        .map(|_| id)
}

/// DirectWrite can return an advance for glyph zero (.notdef). Check the
/// family itself, before GPUI or Windows supplies any per-glyph fallback.
pub(crate) struct LocalFonts(Option<IDWriteFontCollection>);

impl LocalFonts {
    pub(crate) fn installed() -> Self {
        let mut collection = None;
        // SAFETY: Use the local system collection. The shared factory and the
        // collection own their references and the out parameter lives through the call.
        unsafe {
            if let Ok(factory) = DWriteCreateFactory::<IDWriteFactory>(DWRITE_FACTORY_TYPE_SHARED) {
                let _ = factory.GetSystemFontCollection(&mut collection, false);
            }
        }
        Self(collection)
    }

    pub(crate) fn readable(&self, family: &str) -> bool {
        let Some(fonts) = &self.0 else { return false };
        let mut index = 0;
        let mut present = BOOL::default();
        // SAFETY: The string lives through FindFamilyName. Only an index
        // confirmed present in this same collection is used to obtain a face.
        unsafe {
            if fonts
                .FindFamilyName(&HSTRING::from(family), &mut index, &mut present)
                .is_err()
                || !present.as_bool()
            {
                return false;
            }
            let Ok(face) = fonts.GetFontFamily(index).and_then(|family| {
                family.GetFirstMatchingFont(
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                )
            }) else {
                return false;
            };
            !face.IsSymbolFont().as_bool()
                && "Aa0123456789"
                    .chars()
                    .all(|ch| face.HasCharacter(ch as u32).is_ok_and(|ok| ok.as_bool()))
        }
    }
}

pub(crate) fn body_font(system: &TextSystem, selected: &str) -> Font {
    let usable = selected == "Segoe UI"
        || (LocalFonts::installed().readable(selected) && resolves(system, selected).is_some());
    let mut body = font(if usable { selected } else { "Segoe UI" }.to_owned());
    body.features = FontFeatures(Arc::new(vec![("tnum".into(), 1)]));
    body.fallbacks = Some(FontFallbacks::from_fonts(vec![
        "Microsoft YaHei UI".into(),
        "Segoe UI Symbol".into(),
        "Segoe UI".into(),
    ]));
    body
}

/// Tabular table cells must also work on a face without the OpenType tnum feature.
pub(crate) fn number_family(system: &TextSystem) -> &'static str {
    let fonts = LocalFonts::installed();
    ["Consolas", "Cascadia Mono", "Courier New"]
        .into_iter()
        .filter(|family| fonts.readable(family))
        .find(|family| {
            resolves(system, family).is_some_and(|id| {
                let Ok(zero) = system.advance(id, px(14.), '0') else {
                    return false;
                };
                ('1'..='9').all(|ch| {
                    system
                        .advance(id, px(14.), ch)
                        .is_ok_and(|a| a.width == zero.width)
                })
            })
        })
        .unwrap_or("Segoe UI")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logical_sizes_keep_text_zoom_and_spacing_independent() {
        let defaults = Reading::default();
        assert!(defaults.metrics() == Metrics::default());
        for text_size in 12..=18 {
            for ui_scale in 80..=150 {
                let mut previous_row = px(0.);
                for density in Density::ALL {
                    let m = Reading {
                        text_size,
                        ui_scale,
                        density,
                        ..defaults.clone()
                    }
                    .metrics();
                    let factor = f32::from(ui_scale) / 100.;
                    let body = f32::from(text_size) * factor;
                    assert!((f32::from(m.text(14.)) - body).abs() < 0.001);
                    assert!((f32::from(m.text(24.)) - body * 24. / 14.).abs() < 0.001);
                    assert!(m.target() >= px(44.) && m.target() >= m.text(24.));
                    assert!(m.row() >= m.target() && m.row() >= previous_row);
                    assert!(m.narrow(px(720.)) && !m.narrow(px(1600.)));
                    previous_row = m.row();
                }
            }
        }
    }

    #[test]
    fn directwrite_rejects_symbol_and_unknown_families() {
        let fonts = LocalFonts::installed();
        assert!(fonts.readable("Segoe UI"));
        assert!(!fonts.readable("Wingdings"));
        assert!(!fonts.readable("Unavailable Fixture"));
    }
}
