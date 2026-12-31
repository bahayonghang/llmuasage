//! GPUI consumes logical pixels. The Windows backend alone owns monitor DPI.
use std::sync::{Arc, Mutex};

use gpui::{Font, FontFallbacks, FontFeatures, Pixels, Rems, TextSystem, font, px, rems};

use crate::prefs::{Density, Reading};
use windows::{
    Win32::Graphics::DirectWrite::{
        DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_WEIGHT_NORMAL, DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection,
    },
    core::{BOOL, HSTRING},
};

const PREFERRED_NUMBER_FONTS: [&str; 3] = ["Consolas", "Cascadia Mono", "Courier New"];
const FALLBACK_NUMBER_FONT: &str = "Segoe UI";
const MAX_INTERNED_FONTS: usize = 128;
static INTERNED_FONTS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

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

fn static_number_font(name: &str) -> Option<&'static str> {
    PREFERRED_NUMBER_FONTS
        .into_iter()
        .chain(std::iter::once(FALLBACK_NUMBER_FONT))
        .find(|candidate| candidate.eq_ignore_ascii_case(name))
}

fn intern_font_with_cap(
    pool: &mut Vec<&'static str>,
    name: &str,
    cap: usize,
    fallback: &'static str,
) -> &'static str {
    if let Some(known) = static_number_font(name) {
        return known;
    }
    if let Some(&existing) = pool.iter().find(|entry| entry.eq_ignore_ascii_case(name)) {
        return existing;
    }
    if pool.len() >= cap {
        return fallback;
    }
    let leaked: &'static str = Box::leak(name.to_owned().into_boxed_str());
    pool.push(leaked);
    leaked
}

fn intern_verified_font(name: &str, fallback: &'static str) -> &'static str {
    if let Some(known) = static_number_font(name) {
        return known;
    }
    let mut pool = INTERNED_FONTS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    intern_font_with_cap(&mut pool, name, MAX_INTERNED_FONTS, fallback)
}

fn resolves(system: &TextSystem, family: &str) -> Option<gpui::FontId> {
    let id = system.resolve_font(&font(family.to_owned()));
    system
        .get_font_for_id(id)
        .filter(|face| face.family.as_ref().eq_ignore_ascii_case(family))
        .map(|_| id)
}

fn number_font_priority(name: &str) -> (usize, String) {
    let rank = PREFERRED_NUMBER_FONTS
        .iter()
        .position(|preferred| preferred.eq_ignore_ascii_case(name))
        .unwrap_or(PREFERRED_NUMBER_FONTS.len());
    (rank, name.to_lowercase())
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

    pub(crate) fn monospace_digits(&self, system: &TextSystem, family: &str) -> bool {
        self.canonical_monospace_digits(system, family).is_some()
    }

    fn canonical_monospace_digits(&self, system: &TextSystem, family: &str) -> Option<String> {
        if family.trim().is_empty()
            || family.starts_with('@')
            || family.chars().any(char::is_control)
            || !self.readable(family)
        {
            return None;
        }
        let id = resolves(system, family)?;
        let zero = system.advance(id, px(14.), '0').ok()?;
        let equal = ('1'..='9').all(|ch| {
            system
                .advance(id, px(14.), ch)
                .is_ok_and(|advance| advance.width == zero.width)
        });
        if !equal {
            return None;
        }
        system
            .get_font_for_id(id)
            .map(|face| face.family.to_string())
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

pub(crate) fn enumerate_number_fonts(system: &TextSystem) -> Vec<String> {
    let fonts = LocalFonts::installed();
    let mut names: Vec<String> = system
        .all_font_names()
        .into_iter()
        .filter(|name| fonts.monospace_digits(system, name))
        .collect();
    names.sort_by_cached_key(|name| number_font_priority(name));
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

fn auto_number_family(system: &TextSystem, fonts: &LocalFonts) -> &'static str {
    PREFERRED_NUMBER_FONTS
        .into_iter()
        .find(|family| fonts.monospace_digits(system, family))
        .unwrap_or(FALLBACK_NUMBER_FONT)
}

fn resolve_number_family_with(
    selected: Option<&str>,
    fallback: &'static str,
    mut verify: impl FnMut(&str) -> Option<String>,
) -> &'static str {
    let Some(name) = selected else {
        return fallback;
    };
    let Some(canonical) = verify(name) else {
        return fallback;
    };
    intern_verified_font(&canonical, fallback)
}

/// Tabular table cells must also work on a face without the OpenType tnum feature.
pub(crate) fn resolve_number_family(system: &TextSystem, selected: Option<&str>) -> &'static str {
    let fonts = LocalFonts::installed();
    let fallback = auto_number_family(system, &fonts);
    resolve_number_family_with(selected, fallback, |name| {
        fonts.canonical_monospace_digits(system, name)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logical_sizes_keep_text_zoom_and_spacing_independent() {
        let defaults = Reading::default();
        assert!(defaults.metrics() == Metrics::default());
        for text_size in 12..=20 {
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
                    assert!(m.narrow(px(720.)));
                    assert!(!m.narrow(px(1700.)));
                    if text_size <= 18 {
                        assert!(!m.narrow(px(1600.)), "size={text_size} scale={ui_scale}");
                    }
                    if text_size == 20 && ui_scale == 150 {
                        assert!(m.narrow(px(1600.)), "20px@150% breakpoint exceeds 1600px");
                    }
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

    #[test]
    fn bounded_interner_deduplicates_and_respects_cap() {
        let mut pool = Vec::new();
        let first = intern_font_with_cap(&mut pool, "Fixture Mono A", 2, "Consolas");
        let dup = intern_font_with_cap(&mut pool, "fixture mono a", 2, "Consolas");
        assert!(std::ptr::eq(first, dup));
        assert_eq!(pool.len(), 1);

        let builtin = intern_font_with_cap(&mut pool, "consolas", 2, "Segoe UI");
        assert_eq!(builtin, "Consolas");
        assert_eq!(pool.len(), 1);

        let second = intern_font_with_cap(&mut pool, "Fixture Mono B", 2, "Consolas");
        assert_eq!(second, "Fixture Mono B");
        assert_eq!(pool.len(), 2);

        let overflow = intern_font_with_cap(&mut pool, "Fixture Mono C", 2, "Consolas");
        assert_eq!(overflow, "Consolas");
        assert_eq!(pool.len(), 2);
    }

    #[test]
    fn resolve_number_family_falls_back_for_unverified_or_missing_names() {
        let auto = resolve_number_family_with(None, "Consolas", |_| {
            panic!("auto must not verify a selected font")
        });
        assert_eq!(auto, "Consolas");

        let valid = resolve_number_family_with(Some("consolas"), "Courier New", |name| {
            name.eq_ignore_ascii_case("Consolas")
                .then(|| "Consolas".to_owned())
        });
        assert_eq!(valid, "Consolas");

        let rejected = resolve_number_family_with(Some("Proportional"), "Consolas", |_| None);
        assert_eq!(rejected, "Consolas");
    }

    #[test]
    fn number_font_priority_orders_preferred_monospace_families_first() {
        let mut names = vec![
            "Zed Mono".to_owned(),
            "Courier New".to_owned(),
            "Cascadia Mono".to_owned(),
            "Consolas".to_owned(),
            "consolas".to_owned(),
            "Alpha Mono".to_owned(),
        ];
        names.sort_by_cached_key(|name| number_font_priority(name));
        names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        assert_eq!(
            names,
            [
                "Consolas",
                "Cascadia Mono",
                "Courier New",
                "Alpha Mono",
                "Zed Mono",
            ]
        );
    }
}
