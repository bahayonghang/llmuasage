//! The application icon in the title bar, drawn from the same file the build
//! script embeds for the taskbar and the installer uses for setup.
use std::sync::{Arc, OnceLock};

use gpui::{
    App, Image, ImageFormat, IntoElement, RenderImage, Styled, SvgRenderer, Window, img, px,
};

const ICON: &[u8] = include_bytes!("../../packaging/icon.ico");
const SIZE: f32 = 24.;

/// Decoded images for 100, 125, 200 and 250% display scaling.
static FRAMES: [(u8, OnceLock<Arc<RenderImage>>); 4] = [
    (24, OnceLock::new()),
    (32, OnceLock::new()),
    (48, OnceLock::new()),
    (64, OnceLock::new()),
];

pub(super) fn mark() -> impl IntoElement {
    img(|window: &mut Window, cx: &mut App| {
        Some(Ok(frame(SIZE * window.scale_factor(), cx.svg_renderer())))
    })
    .size(px(SIZE))
    .flex_shrink_0()
}

/// The smallest image that covers the device pixels avoids both blurred
/// enlargement and the aliasing of shrinking the 256 px image to a title bar.
fn frame(device: f32, decoder: SvgRenderer) -> Arc<RenderImage> {
    let (width, cached) = FRAMES
        .iter()
        .find(|(width, _)| f32::from(*width) >= device)
        .unwrap_or(&FRAMES[FRAMES.len() - 1]);
    cached
        .get_or_init(|| {
            Image::from_bytes(ImageFormat::Png, source(*width).to_vec())
                .to_image_data(decoder)
                .expect("packaging/icon.ico is checked by the tests")
        })
        .clone()
}

fn source(width: u8) -> &'static [u8] {
    let entry = ICON[6..]
        .as_chunks::<16>()
        .0
        .iter()
        .find(|entry| entry[0] == width)
        .expect("packaging/icon.ico has every title bar size");
    let field = |at: usize| u32::from_le_bytes(entry[at..at + 4].try_into().unwrap()) as usize;
    let (length, offset) = (field(8), field(12));
    &ICON[offset..offset + length]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        platform::{Contrast, EffectiveMaterial},
        theme::Sky,
    };

    type Color = [f64; 3];

    fn drawn(device: f32) -> Arc<RenderImage> {
        frame(device, SvgRenderer::new(Arc::new(())))
    }

    fn over(top: Color, alpha: f64, below: Color) -> Color {
        std::array::from_fn(|i| top[i] * alpha + below[i] * (1. - alpha))
    }

    fn ratio(a: Color, b: Color) -> f64 {
        let luminance = |color: Color| {
            let [r, g, b] = color.map(|x| {
                if x <= 0.04045 {
                    x / 12.92
                } else {
                    ((x + 0.055) / 1.055).powf(2.4)
                }
            });
            r * 0.2126 + g * 0.7152 + b * 0.0722
        };
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    fn strips() -> Vec<(String, Color)> {
        let mut found = Vec::new();
        for (name, light, oled) in [
            ("light", true, false),
            ("dark", false, false),
            ("oled", false, true),
        ] {
            for material in [
                EffectiveMaterial::Solid,
                EffectiveMaterial::Mica,
                EffectiveMaterial::MicaAlt,
                EffectiveMaterial::Acrylic,
            ] {
                for wash in [0, 100] {
                    let strip = Sky::new(light, oled, None).chrome(material, wash).strip;
                    for wallpaper in [0., 1.] {
                        found.push((
                            format!("{name} {material:?} {wash} {wallpaper}"),
                            over(
                                [strip.r, strip.g, strip.b].map(f64::from),
                                strip.a.into(),
                                [wallpaper; 3],
                            ),
                        ));
                    }
                }
            }
        }
        // Window and text colours of the four contrast themes in Windows 11.
        for (name, background, text) in [
            ("night sky", 0x000000, 0xffffff),
            ("aquatic", 0x202020, 0xffffff),
            ("dusk", 0x2d3236, 0xffffff),
            ("desert", 0xfffaef, 0x3d3d3d),
        ] {
            let system = Contrast {
                background,
                text,
                highlight: text,
                selected_text: background,
            };
            let strip = Sky::new(false, false, Some(system))
                .chrome(EffectiveMaterial::Solid, 50)
                .strip;
            found.push((name.into(), [strip.r, strip.g, strip.b].map(f64::from)));
        }
        found
    }

    #[test]
    fn title_bar_uses_the_icon_image_that_covers_each_display_scale() {
        for (scale, width) in [
            (1., 24),
            (1.25, 32),
            (1.5, 48),
            (1.75, 48),
            (2., 48),
            (2.5, 64),
            (3., 64),
        ] {
            let size = drawn(SIZE * scale).size(0);
            assert_eq!((size.width.0, size.height.0), (width, width), "{scale}");
        }
    }

    #[test]
    fn title_bar_icon_is_recognisable_in_every_theme() {
        for scale in [1., 1.25, 1.5, 2.] {
            let image = drawn(SIZE * scale);
            let pixels: Vec<(Color, f64)> = image
                .as_bytes(0)
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|bgra| {
                    let [b, g, r, a] = [0, 1, 2, 3].map(|i| f64::from(bgra[i]) / 255.);
                    ([r, g, b], a)
                })
                .collect();
            let share = |against: Color, below: Color| {
                let distinct = pixels
                    .iter()
                    .filter(|(color, alpha)| ratio(over(*color, *alpha, below), against) >= 3.);
                distinct.count() as f64 / pixels.len() as f64
            };
            // The bars sit on the icon's own opaque plate, so they keep their
            // contrast whatever theme or wallpaper is behind the title bar.
            let mut plate: Vec<Color> = pixels
                .iter()
                .filter(|(_, alpha)| *alpha == 1.)
                .map(|(color, _)| *color)
                .collect();
            plate.sort_by(|a, b| a.iter().sum::<f64>().total_cmp(&b.iter().sum()));
            let plate = plate[plate.len() / 2];
            let bars = share(plate, plate);
            assert!(bars >= 0.1, "{scale}: bars cover {bars} of the icon");
            // A dark title bar can hide the edge of the plate, and a light one
            // can hide part of the bars. At least an area the size of half the
            // bars must still stand out from the title bar itself.
            for (theme, strip) in strips() {
                let visible = share(strip, strip);
                assert!(visible >= bars / 2., "{scale} {theme}: {visible} of {bars}");
            }
        }
    }
}
