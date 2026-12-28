//! Original llmusage line drawings. Coordinates are local to an 18-unit grid,
//! so no system icon font, downloaded assets or fallback glyphs are needed.
use gpui::{IntoElement, PathBuilder, Styled, canvas, point, px};

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Minimize,
    Maximize,
    Restore,
    Close,
}

impl Icon {
    fn lines(self) -> &'static [&'static [(u8, u8)]] {
        match self {
            Self::Minimize => &[&[(4, 9), (14, 9)]],
            Self::Maximize => &[&[(4, 4), (14, 4), (14, 14), (4, 14), (4, 4)]],
            Self::Restore => &[
                &[(4, 6), (12, 6), (12, 14), (4, 14), (4, 6)],
                &[(6, 6), (6, 4), (14, 4), (14, 12), (12, 12)],
            ],
            Self::Close => &[&[(4, 4), (14, 14)], &[(4, 14), (14, 4)]],
        }
    }

    pub(super) fn draw(self) -> impl IntoElement {
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let mut path = PathBuilder::stroke(px(1.4));
                for line in self.lines() {
                    for (i, &(x, y)) in line.iter().enumerate() {
                        let point = bounds.origin + point(px(x.into()), px(y.into()));
                        if i == 0 {
                            path.move_to(point);
                        } else {
                            path.line_to(point);
                        }
                    }
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, window.text_style().color);
                }
            },
        )
        .size(px(18.))
        .flex_shrink_0()
    }
}
