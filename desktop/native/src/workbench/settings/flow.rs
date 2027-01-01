//! 设置页的卡片流。窗口够宽时左右两组各成一列，否则依次排成一列。
//!
//! 列数变化会改变每一项的位置。这里记住当前看到哪一项，换列后把它放回原处，
//! 并负责把搜索跳转和键盘焦点指向的那一项滚动到可见处。
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gpui::{
    AnyElement, App, Bounds, Div, Pixels, ScrollHandle, Window, div, point, prelude::*, px,
};

use super::controls::CARD_OUTER_GAP;
use crate::theme::Metrics;

/// 可用宽度达到此值时排成两列。可用宽度不含导航栏和内容区左右内边距。
const TWO_COLUMNS_FROM: f32 = 1120.;
const TWO_COLUMNS_MAX: f32 = 1440.;
const ONE_COLUMN_MAX: f32 = 980.;
/// 内容区左右内边距，随密度变化。
pub(super) const INSET: f32 = 20.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Flow {
    pub(super) columns: bool,
    /// 整个卡片流的宽度，双列时含列间距。
    pub(super) width: Pixels,
}

impl Flow {
    pub(super) fn in_window(window: Pixels, metrics: Metrics) -> Self {
        let rail = metrics.rail(metrics.narrow(window));
        Self::fit(window - rail - metrics.gap(INSET) * 2., metrics)
    }

    fn fit(available: Pixels, metrics: Metrics) -> Self {
        let threshold = metrics
            .px(TWO_COLUMNS_FROM)
            .max(metrics.text(TWO_COLUMNS_FROM));
        let columns = available >= threshold;
        let limit = if columns {
            TWO_COLUMNS_MAX
        } else {
            ONE_COLUMN_MAX
        };
        Self {
            columns,
            width: available.min(metrics.px(limit)),
        }
    }

    /// 搜索结果始终单列。
    pub(super) fn single(self, metrics: Metrics) -> Self {
        Self {
            columns: false,
            width: self.width.min(metrics.px(ONE_COLUMN_MAX)),
        }
    }

    /// 左列在前、右列在后，各按内容高度排列。控件的先后因此与视觉顺序一致。
    /// `moved` 在换列改变滚动位置之后调用。
    pub(super) fn arrange(
        self,
        groups: [Vec<AnyElement>; 2],
        follow: Follow,
        metrics: Metrics,
        moved: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Div {
        let measured = Rc::new(RefCell::new(Vec::new()));
        let column = |items: Vec<AnyElement>| {
            let measured = measured.clone();
            div()
                .flex_1()
                .min_w_0()
                .children(items)
                .on_children_prepainted(move |items, _, _| measured.borrow_mut().extend(items))
        };
        let [mut left, right] = groups;
        let row = div()
            .flex()
            .items_start()
            .gap(metrics.gap(CARD_OUTER_GAP))
            .w_full()
            .max_w(self.width);
        let row = if self.columns {
            row.child(column(left)).child(column(right))
        } else {
            left.extend(right);
            row.child(column(left))
        };
        let moved = Rc::new(moved);
        row.on_children_prepainted(move |_, window, _| {
            let Follow {
                scroll,
                place,
                aim,
                pivot,
            } = &follow;
            let bounds = scroll.bounds();
            let view = View {
                top: bounds.top(),
                height: bounds.size.height,
                offset: scroll.offset().y,
                max: scroll.max_offset().y,
            };
            let items = measured.take();
            let Some(settled) = place.settle(self.columns, &items, *aim, *pivot, view) else {
                return;
            };
            let (scroll, moved) = (scroll.clone(), moved.clone());
            window.on_next_frame(move |window, cx| {
                scroll.set_offset(point(scroll.offset().x, settled.offset));
                if settled.moved {
                    moved(window, cx);
                }
                window.refresh();
            });
        })
    }

    /// 一张卡片的宽度。
    pub(super) fn card(self, metrics: Metrics) -> Pixels {
        if self.columns {
            (self.width - metrics.gap(CARD_OUTER_GAP)) / 2.
        } else {
            self.width
        }
    }
}

/// 本帧要把哪一项滚动到可见处。序号按左列在前、右列在后计算。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) enum Aim {
    #[default]
    None,
    /// 顶到列表上沿。
    Top(usize),
    /// 只在露不全时滚动。
    Visible(usize),
}

/// 卡片流所在的滚动区域，以及本帧要对准的项。
pub(super) struct Follow {
    pub(super) scroll: ScrollHandle,
    pub(super) place: Place,
    pub(super) aim: Aim,
    /// 换列时必须留在原处的一项，例如浮层的触发按钮。
    pub(super) pivot: Option<usize>,
}

#[derive(Clone, Copy)]
struct View {
    top: Pixels,
    height: Pixels,
    offset: Pixels,
    max: Pixels,
}

/// 换列前看到的那一项，以及它离列表上沿多远。
#[derive(Clone, Copy, Debug)]
struct Held {
    columns: bool,
    item: usize,
    gap: Pixels,
    /// 放回原处后的滚动位置。用户没有再滚动时，来回换列都以同一项为准。
    offset: Pixels,
}

#[derive(Default)]
struct Seen {
    held: Cell<Option<Held>>,
    /// 上一帧各项离列表上沿的距离。
    tops: RefCell<Vec<Pixels>>,
}

/// 一个分类的滚动位置。
#[derive(Clone, Default)]
pub(super) struct Place(Rc<Seen>);

#[derive(Debug, PartialEq)]
struct Settled {
    offset: Pixels,
    /// 换列后焦点可能被挤出可见处，需要再核对一次。
    moved: bool,
}

impl Place {
    /// 返回需要改成的滚动位置。
    fn settle(
        &self,
        columns: bool,
        items: &[Bounds<Pixels>],
        aim: Aim,
        pivot: Option<usize>,
        view: View,
    ) -> Option<Settled> {
        let gap = |item: usize| items.get(item).map(|bounds| bounds.top() - view.top);
        let move_to = |item: usize, wanted: Pixels| {
            let offset = gap(item).map_or(view.offset, |now| view.offset + wanted - now);
            offset.clamp(-view.max, px(0.))
        };
        let mut held = self.0.held.get();
        let mut offset = view.offset;
        let moved = match (aim, held) {
            (Aim::Top(item), _) => {
                offset = move_to(item, px(0.));
                false
            }
            (_, Some(before)) if before.columns != columns => {
                let tops = self.0.tops.borrow();
                let kept = pivot.and_then(|item| Some((item, *tops.get(item)?)));
                let (item, gap) = kept.unwrap_or((before.item, before.gap));
                offset = move_to(item, gap);
                held = Some(Held {
                    columns,
                    item,
                    gap,
                    offset,
                });
                true
            }
            (Aim::Visible(item), _) => {
                if let Some(bounds) = items.get(item) {
                    let bottom = view.top + view.height;
                    if bounds.top() < view.top || bounds.size.height > view.height {
                        offset = move_to(item, px(0.));
                    } else if bounds.bottom() > bottom {
                        offset = move_to(item, view.height - bounds.size.height);
                    }
                }
                false
            }
            (Aim::None, _) => false,
        };
        let shift = offset - view.offset;
        self.0
            .tops
            .replace(items.iter().map(|b| b.top() + shift - view.top).collect());
        if held.is_none_or(|held| (held.offset - offset).abs() > px(1.)) {
            // 只剩一条边的卡片不算正在看的内容。先找露出一半，或占了半屏的那一项。
            let shown = |bounds: &Bounds<Pixels>| {
                let top = bounds.top() + shift - view.top;
                (top + bounds.size.height).min(view.height) - top.max(px(0.))
            };
            let item = items
                .iter()
                .position(|b| shown(b) >= b.size.height.min(view.height) / 2.)
                .or_else(|| items.iter().position(|b| shown(b) > px(0.)));
            held = item.and_then(|item| {
                Some(Held {
                    columns,
                    item,
                    gap: gap(item)? + shift,
                    offset,
                })
            });
        } else if let Some(held) = &mut held {
            held.columns = columns;
        }
        self.0.held.set(held);
        (shift.abs() > px(0.5)).then_some(Settled { offset, moved })
    }
}

#[cfg(test)]
mod tests {
    use gpui::size;

    use super::*;
    use crate::prefs::{Density, Reading};

    fn metrics(text_size: u8, ui_scale: u8) -> Metrics {
        Reading {
            text_size,
            ui_scale,
            density: Density::Standard,
            ..Reading::default()
        }
        .metrics()
    }

    #[test]
    fn two_columns_start_at_1120_available_pixels() {
        let defaults = metrics(14, 100);
        let narrow = Flow::fit(px(1119.), defaults);
        assert_eq!((narrow.columns, narrow.width), (false, px(980.)));
        let wide = Flow::fit(px(1120.), defaults);
        assert_eq!((wide.columns, wide.width), (true, px(1120.)));
        assert_eq!(Flow::fit(px(3000.), defaults).width, px(1440.));
        assert_eq!(Flow::fit(px(600.), defaults).width, px(600.));
    }

    #[test]
    fn default_windows_switch_between_1360_and_1440() {
        let columns = |window| Flow::in_window(px(window), metrics(14, 100)).columns;
        for window in [720., 1280., 1360., 1391.] {
            assert!(!columns(window), "{window}");
        }
        for window in [1392., 1440., 1600., 1920., 2560.] {
            assert!(columns(window), "{window}");
        }
    }

    #[test]
    fn larger_text_or_zoom_moves_the_threshold_by_whichever_is_greater() {
        // 20px 字号换算为 1600，150% 缩放换算为 1680，两者叠加为 2400。
        for (text, scale, threshold) in [
            (20, 100, 1600.),
            (14, 150, 1680.),
            (20, 150, 2400.),
            (12, 100, 1120.),
            (14, 80, 896.),
        ] {
            let m = metrics(text, scale);
            assert!(!Flow::fit(px(threshold - 1.), m).columns, "{text}/{scale}");
            assert!(Flow::fit(px(threshold + 0.01), m).columns, "{text}/{scale}");
        }
    }

    #[test]
    fn two_cards_and_their_gap_fill_the_flow() {
        let m = metrics(14, 100);
        assert_eq!(Flow::fit(px(1440.), m).card(m), px(712.));
        assert_eq!(Flow::fit(px(1119.), m).card(m), px(980.));
        assert_eq!(Flow::fit(px(1440.), m).single(m).card(m), px(980.));
    }

    const TOP: Pixels = px(100.);
    const HEIGHT: Pixels = px(600.);
    const LEFT: [f32; 2] = [1400., 900.];
    const RIGHT: [f32; 2] = [400., 500.];

    /// 与界面相同的排法：左列两项，右列两项，单列时依次相接。
    struct Page {
        place: Place,
        columns: bool,
        offset: Pixels,
    }

    impl Page {
        fn new(columns: bool) -> Self {
            let mut page = Self {
                place: Place::default(),
                columns,
                offset: px(0.),
            };
            page.draw(Aim::None, None);
            page
        }

        fn items(&self) -> Vec<Bounds<Pixels>> {
            let mut items = Vec::new();
            let mut y = TOP + self.offset;
            for (index, height) in LEFT.into_iter().chain(RIGHT).enumerate() {
                if self.columns && index == LEFT.len() {
                    y = TOP + self.offset;
                }
                items.push(Bounds::new(point(px(0.), y), size(px(500.), px(height))));
                y += px(height);
            }
            items
        }

        fn draw(&mut self, aim: Aim, pivot: Option<usize>) -> Option<Settled> {
            let [left, right] = [LEFT, RIGHT].map(|side| side.iter().sum::<f32>());
            let tall = if self.columns {
                left.max(right)
            } else {
                left + right
            };
            let max = (px(tall) - HEIGHT).max(px(0.));
            self.offset = self.offset.clamp(-max, px(0.));
            let view = View {
                top: TOP,
                height: HEIGHT,
                offset: self.offset,
                max,
            };
            let settled = self
                .place
                .settle(self.columns, &self.items(), aim, pivot, view);
            if let Some(settled) = &settled {
                self.offset = settled.offset;
            }
            settled
        }

        fn scroll(&mut self, offset: f32) {
            self.offset = px(offset);
            self.draw(Aim::None, None);
        }

        fn switch(&mut self, pivot: Option<usize>) {
            self.columns = !self.columns;
            self.draw(Aim::None, pivot);
            assert_eq!(self.draw(Aim::None, pivot), None, "settles in one step");
        }

        /// 某一项离列表上沿的距离。
        fn at(&self, item: usize) -> Pixels {
            self.items()[item].top() - TOP
        }
    }

    #[test]
    fn switching_columns_keeps_the_same_setting_in_view() {
        let mut page = Page::new(false);
        // 第三项滚到上沿下方 20 处，前一项只剩一条边，不以它为准。
        page.scroll(-2280.);
        page.switch(None);
        assert_eq!(page.at(2), px(0.), "the right column starts here");
        page.switch(None);
        assert_eq!(page.offset, px(-2280.), "back where it was");

        // 滚到最底时看到的是右列最后一项，双列中它仍在原处。
        page.scroll(-2600.);
        page.switch(None);
        assert_eq!(page.at(3), px(100.));
        page.switch(None);
        assert_eq!(page.offset, px(-2600.));
    }

    #[test]
    fn scrolling_between_switches_follows_the_new_position() {
        let mut page = Page::new(false);
        page.scroll(-500.);
        page.switch(None);
        assert_eq!(page.offset, px(-500.));
        page.scroll(-1450.);
        page.switch(None);
        assert_eq!(page.at(1), px(-50.));
    }

    #[test]
    fn an_open_popover_keeps_its_trigger_in_place() {
        let mut page = Page::new(true);
        page.scroll(-120.);
        page.switch(Some(3));
        assert_eq!(page.at(3), px(280.), "same distance as in two columns");
        page.switch(Some(3));
        assert_eq!(page.at(3), px(280.));
    }

    #[test]
    fn switching_asks_to_check_the_focus_again() {
        let mut page = Page::new(true);
        page.switch(None);
        page.scroll(-2600.);
        page.columns = true;
        let settled = page.draw(Aim::None, None).expect("a new position");
        assert!(settled.moved);
    }

    #[test]
    fn a_jump_lands_at_the_top_in_either_column() {
        for columns in [false, true] {
            let mut page = Page::new(columns);
            page.scroll(-900.);
            page.draw(Aim::Top(1), None);
            assert_eq!(page.at(1), px(0.), "{columns}");
            // 右列短，跳转目标尽量靠上，不滚出范围，也不反复重绘。
            page.draw(Aim::Top(3), None);
            let at = page.at(3);
            assert!(at >= px(0.) && at + px(RIGHT[1]) <= HEIGHT, "{at:?}");
            assert_eq!(page.draw(Aim::Top(3), None), None);
        }
    }

    #[test]
    fn a_focused_item_scrolls_only_when_it_is_cut_off() {
        let mut page = Page::new(true);
        assert_eq!(page.draw(Aim::Visible(2), None), None);
        page.draw(Aim::Visible(3), None);
        assert_eq!(page.at(3) + px(RIGHT[1]), HEIGHT);
        page.draw(Aim::Visible(2), None);
        assert_eq!(page.at(2), px(0.));
    }
}
