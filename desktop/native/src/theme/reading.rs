//! GPUI consumes logical pixels. The Windows backend alone owns monitor DPI.
use std::sync::Arc;

use gpui::{Font, FontFallbacks, FontFeatures, Pixels, Rems, TextSystem, font, px, rems};

use crate::prefs::{Density, Reading};

#[derive(Clone, Copy)]
pub(crate) struct Metrics {
    scale: f32,
    type_ratio: f32,
    density: Density,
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

pub(crate) fn body_font(system: &TextSystem, selected: &str) -> Font {
    let usable = resolves(system, selected).is_some_and(|id| {
        ['A', 'a', '0']
            .into_iter()
            .all(|ch| system.advance(id, px(14.), ch).is_ok())
    });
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
    ["Consolas", "Cascadia Mono", "Courier New"]
        .into_iter()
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
