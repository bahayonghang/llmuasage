//! Original llmusage line drawings. Coordinates are local to an 18-unit grid,
//! so no system icon font, downloaded assets or fallback glyphs are needed.
use gpui::{IntoElement, PathBuilder, Styled, canvas, point, px};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Icon {
    Previous,
    Next,
    Down,
    Minimize,
    Maximize,
    Restore,
    Close,
    Rail,
    Overview,
    Records,
    Sessions,
    Behavior,
    Usage,
    Status,
    Quota,
    Idle,
    Sync,
    Stopping,
    Done,
    Warning,
    Waiting,
    Refresh,
    Theme,
    Language,
    Filters,
    Export,
}

impl Icon {
    fn lines(self) -> &'static [&'static [(u8, u8)]] {
        match self {
            Self::Previous => &[&[(12, 3), (6, 9), (12, 15)]],
            Self::Next => &[&[(6, 3), (12, 9), (6, 15)]],
            Self::Down => &[&[(3, 6), (9, 12), (15, 6)]],
            Self::Minimize => &[&[(4, 9), (14, 9)]],
            Self::Maximize => &[&[(4, 4), (14, 4), (14, 14), (4, 14), (4, 4)]],
            Self::Restore => &[
                &[(4, 6), (12, 6), (12, 14), (4, 14), (4, 6)],
                &[(6, 6), (6, 4), (14, 4), (14, 12), (12, 12)],
            ],
            Self::Rail => &[
                &[(2, 3), (16, 3), (16, 15), (2, 15), (2, 3)],
                &[(7, 3), (7, 15)],
            ],
            Self::Overview => &[
                &[(2, 2), (7, 2), (7, 9), (2, 9), (2, 2)],
                &[(11, 2), (16, 2), (16, 6), (11, 6), (11, 2)],
                &[(2, 13), (7, 13), (7, 16), (2, 16), (2, 13)],
                &[(11, 10), (16, 10), (16, 16), (11, 16), (11, 10)],
            ],
            Self::Records => &[
                &[(2, 2), (16, 2), (16, 16), (2, 16), (2, 2)],
                &[(2, 7), (16, 7)],
                &[(2, 11), (16, 11)],
                &[(7, 7), (7, 16)],
            ],
            Self::Sessions => &[
                &[(2, 2), (12, 2), (12, 10), (6, 10), (2, 13), (2, 2)],
                &[(14, 6), (16, 6), (16, 16), (12, 13), (8, 13)],
            ],
            Self::Behavior => &[&[(1, 10), (5, 10), (8, 3), (11, 15), (14, 8), (17, 8)]],
            Self::Usage => &[
                &[(2, 2), (2, 16), (16, 16)],
                &[(6, 13), (6, 8)],
                &[(10, 13), (10, 4)],
                &[(14, 13), (14, 6)],
            ],
            Self::Status => &[
                &[(2, 2), (16, 2), (16, 13), (2, 13), (2, 2)],
                &[(9, 13), (9, 16)],
                &[(5, 16), (13, 16)],
                &[(5, 5), (8, 8), (5, 11)],
                &[(10, 10), (13, 10)],
            ],
            Self::Quota => &[
                &[
                    (2, 14),
                    (2, 9),
                    (4, 5),
                    (7, 3),
                    (11, 3),
                    (14, 5),
                    (16, 9),
                    (16, 14),
                    (2, 14),
                ],
                &[(8, 12), (12, 7)],
            ],
            Self::Idle => &[
                &[
                    (1, 9),
                    (2, 5),
                    (5, 2),
                    (9, 1),
                    (13, 2),
                    (16, 5),
                    (17, 9),
                    (16, 13),
                    (13, 16),
                    (9, 17),
                    (5, 16),
                    (2, 13),
                    (1, 9),
                ],
                &[(9, 5), (9, 9), (12, 11)],
            ],
            Self::Stopping => &[&[(3, 3), (15, 3), (15, 15), (3, 15), (3, 3)]],
            Self::Sync => &[
                &[(2, 8), (3, 5), (6, 3), (11, 3), (15, 6)],
                &[(15, 2), (15, 6), (11, 6)],
                &[(16, 10), (15, 13), (12, 15), (7, 15), (3, 12)],
                &[(3, 16), (3, 12), (7, 12)],
            ],
            Self::Done => &[&[(2, 9), (7, 14), (16, 4)]],
            Self::Warning => &[
                &[(1, 15), (9, 2), (17, 15), (1, 15)],
                &[(9, 6), (9, 10)],
                &[(9, 11), (9, 13)],
            ],
            Self::Waiting => &[&[
                (4, 2),
                (14, 2),
                (14, 5),
                (6, 13),
                (6, 16),
                (14, 16),
                (14, 13),
                (4, 5),
                (4, 2),
            ]],
            Self::Refresh => &[
                &[
                    (15, 7),
                    (13, 4),
                    (10, 2),
                    (6, 3),
                    (3, 6),
                    (2, 10),
                    (4, 14),
                    (8, 16),
                    (12, 15),
                    (15, 12),
                ],
                &[(15, 2), (15, 7), (10, 7)],
            ],
            Self::Theme => &[&[
                (8, 2),
                (5, 3),
                (2, 7),
                (3, 12),
                (6, 15),
                (11, 16),
                (15, 13),
                (16, 10),
                (12, 11),
                (9, 9),
                (7, 6),
                (8, 2),
            ]],
            Self::Language => &[
                &[(1, 4), (10, 4)],
                &[(5, 1), (5, 4)],
                &[(8, 4), (6, 9), (1, 13)],
                &[(3, 6), (7, 11)],
                &[(8, 16), (12, 6), (16, 16)],
                &[(10, 13), (14, 13)],
            ],
            Self::Filters => &[&[
                (1, 3),
                (17, 3),
                (11, 10),
                (11, 14),
                (7, 16),
                (7, 10),
                (1, 3),
            ]],
            Self::Export => &[
                &[(2, 11), (2, 16), (16, 16), (16, 11)],
                &[(9, 1), (9, 12)],
                &[(5, 8), (9, 12), (13, 8)],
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
