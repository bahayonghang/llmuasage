//! 应用内的浮层。内容由调用方绘制，贴靠、翻转、遮挡、关闭和焦点往返都在这里。
//!
//! 打开状态归 [`Workbench`] 所有，所以同一时间只有一个。浮层自成一个 Tab 组，
//! 排在触发按钮之后，内容的 Tab 次序从 0 编起即可。内容更新时要留住当前焦点
//! 所在的控件，焦点离开浮层就会关闭它。
use gpui::{
    Anchor, AnyElement, Bounds, Context, Div, Entity, FocusHandle, Pixels, Point, Role, Size,
    Stateful, Subscription, Window, anchored, canvas, div, point, prelude::*, px, rgb, size,
};

use super::{Workbench, field::Field};
use crate::theme::{Sky, type_size};

const GAP: Pixels = px(4.);
const MARGIN: Pixels = px(8.);
/// 标题栏含窗口按钮，浮层上翻时不盖住它。
const CAPTION: Pixels = px(48.);

/// 面板的上限尺寸，以及它的哪个角落在窗口的哪一点。
#[derive(Debug, PartialEq)]
struct Placement {
    size: Size<Pixels>,
    at: Point<Pixels>,
    corner: Anchor,
}

/// 只看触发按钮的位置和期望尺寸，不看内容的实际高度。筛选让列表变短时，
/// 面板因此不会从按钮上方跳到下方。
fn place(target: Bounds<Pixels>, window: Size<Pixels>, preferred: Size<Pixels>) -> Placement {
    let floor = window.height - MARGIN;
    let below = floor - (target.bottom() + GAP);
    let above = target.top() - GAP - CAPTION;
    let opens_below = below >= preferred.height || below >= above;
    let full = floor - CAPTION;
    let room = if opens_below { below } else { above }.min(full);
    // 两侧都容不下大半内容时，宁可盖住按钮，也不把内容压成一条缝。
    let room = if room * 1.5 < preferred.height {
        full
    } else {
        room
    };
    let size = size(
        preferred.width.min(window.width - MARGIN * 2.),
        preferred.height.min(room).max(px(0.)),
    );
    let align_right = target.center().x > window.width * 0.5;
    let x = if align_right {
        target.right()
    } else {
        target.left()
    };
    let (y, corner) = if opens_below {
        (
            (target.bottom() + GAP)
                .min(floor - size.height)
                .max(CAPTION),
            if align_right {
                Anchor::TopRight
            } else {
                Anchor::TopLeft
            },
        )
    } else {
        (
            (target.top() - GAP).max(CAPTION + size.height).min(floor),
            if align_right {
                Anchor::BottomRight
            } else {
                Anchor::BottomLeft
            },
        )
    };
    Placement {
        size,
        at: point(x, y),
        corner,
    }
}

/// 触发按钮被滚动区域裁掉的高度，以及当时的窗口尺寸。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Clipped {
    hidden: Pixels,
    window: Size<Pixels>,
}

impl Clipped {
    fn new(target: Bounds<Pixels>, clip: Bounds<Pixels>, window: Size<Pixels>) -> Self {
        let shown = target.bottom().min(clip.bottom()) - target.top().max(clip.top());
        Self {
            hidden: target.size.height - shown.max(px(0.)),
            window,
        }
    }

    /// 打开期间布局没有让按钮比 `opened` 时更难看到，关闭后页面就留在原处。
    fn stays(self, opened: Self) -> bool {
        let slack = px(0.5);
        self.hidden <= slack || self.window == opened.window && self.hidden <= opened.hidden + slack
    }
}

pub(super) struct Popover {
    id: &'static str,
    trigger: FocusHandle,
    /// 触发按钮在第一帧和最近一帧里的样子。
    clipped: Option<(Clipped, Clipped)>,
    scope: FocusHandle,
    fields: Vec<Entity<Field>>,
    _leave: Subscription,
}

/// 浮层的名称和内容的期望尺寸。边框与内边距由浮层另加，窗口放不下时会收小。
pub(super) struct Surface {
    pub id: &'static str,
    pub label: &'static str,
    pub content: Size<Pixels>,
}

impl Workbench {
    /// 打开浮层并把焦点移到 `first`，已打开的另一个随之关闭。`fields` 列出
    /// 内容里的输入框，其中任何一个正在组字时，Esc 先交给输入法。
    pub(super) fn open_popover(
        &mut self,
        id: &'static str,
        trigger: &FocusHandle,
        first: &FocusHandle,
        fields: Vec<Entity<Field>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scope = cx.focus_handle();
        let leave = cx.on_focus_out(&scope, window, |_, _, window, cx| {
            // 切到别的窗口不算离开，回来时浮层还在原处。
            if !window.is_window_active() {
                return;
            }
            // 焦点通知发生在绘制途中，推迟到绘制之后才能触发重绘。
            cx.defer_in(window, |view, window, cx| {
                if view
                    .popover
                    .take_if(|open| !open.scope.contains_focused(window, cx))
                    .is_some()
                {
                    cx.notify();
                }
            });
        });
        self.popover = Some(Popover {
            id,
            trigger: trigger.clone(),
            clipped: None,
            scope,
            fields,
            _leave: leave,
        });
        window.focus(first, cx);
        cx.notify();
    }

    pub(super) fn popover_open(&self, id: &'static str) -> bool {
        self.popover.as_ref().is_some_and(|open| open.id == id)
    }

    /// 关闭浮层并把焦点还给触发按钮。没有打开的浮层时返回 `false`。
    /// 页面留在原处，除非打开期间的布局变化遮住了按钮。
    pub(super) fn close_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(open) = self.popover.take() else {
            return false;
        };
        if open.clipped.is_none_or(|(first, last)| last.stays(first)) {
            self.reveal.keep(&open.trigger);
        }
        window.focus(&open.trigger, cx);
        cx.notify();
        true
    }

    /// Esc 与 Alt+Left 的最上层。返回 `true` 表示这次按键已有归属。
    pub(super) fn back_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(open) = &self.popover
            && open.fields.iter().any(|field| field.read(cx).composing())
        {
            cx.propagate();
            return true;
        }
        self.close_popover(window, cx)
    }

    /// 给触发按钮接上浮层。`draw` 只在打开时调用，收到的是内容实际可用的尺寸。
    /// `focus` 是按钮自己的焦点。用鼠标按下露不全的按钮时，页面不随焦点滚动。
    pub(super) fn with_popover(
        &self,
        trigger: Stateful<Div>,
        focus: &FocusHandle,
        surface: Surface,
        sky: Sky,
        cx: &Context<Self>,
        draw: impl FnOnce(&Self, Size<Pixels>, &Context<Self>) -> AnyElement + 'static,
    ) -> Div {
        let open = self
            .popover
            .as_ref()
            .filter(|open| open.id == surface.id)
            .map(|open| (open.scope.clone(), open.trigger.tab_index));
        let focus = focus.clone();
        let trigger = trigger
            .aria_expanded(open.is_some())
            .on_any_mouse_down(cx.listener(move |view, _, _, _| view.reveal.keep(&focus)));
        let host = div().relative().min_w_0().child(trigger);
        let Some((scope, order)) = open else {
            return host;
        };
        let view = cx.entity();
        host.child(
            canvas(
                move |target, window, cx| {
                    let padding = sky.metrics.gap(12.);
                    let frame = (padding + px(1.)) * 2.;
                    let viewport = window.viewport_size();
                    let clipped = Clipped::new(target, window.content_mask().bounds, viewport);
                    let placed = place(
                        target,
                        viewport,
                        size(
                            surface.content.width + frame,
                            surface.content.height + frame,
                        ),
                    );
                    let room = size(
                        (placed.size.width - frame).max(px(0.)),
                        (placed.size.height - frame).max(px(0.)),
                    );
                    let mut layer = view.update(cx, |view, cx| {
                        if let Some(open) = &mut view.popover {
                            let first = open.clipped.map_or(clipped, |(first, _)| first);
                            open.clipped = Some((first, clipped));
                        }
                        let panel = div()
                            .id(surface.id)
                            .accessibility_id(surface.id)
                            .role(Role::Group)
                            .aria_label(surface.label)
                            .track_focus(&scope)
                            .tab_index(order)
                            .tab_group()
                            .occlude()
                            .w(placed.size.width)
                            .max_h(placed.size.height)
                            .overflow_y_scroll()
                            .p(padding)
                            .rounded(px(8.))
                            .border_1()
                            .border_color(rgb(sky.control_edge))
                            .bg(rgb(sky.sheet))
                            // 延迟绘制不继承所在位置的文字样式。
                            .font(view.font.clone())
                            .text_size(type_size(14.))
                            .line_height(type_size(24.))
                            .text_color(rgb(sky.ink))
                            .child(draw(view, room, cx));
                        div()
                            .w(viewport.width)
                            .h(viewport.height)
                            .occlude()
                            .on_any_mouse_down(cx.listener(|view, _, window, cx| {
                                view.close_popover(window, cx);
                                window.prevent_default();
                                cx.stop_propagation();
                            }))
                            .child(
                                anchored()
                                    .position(placed.at)
                                    .anchor(placed.corner)
                                    .snap_to_window_with_margin(MARGIN)
                                    .child(panel),
                            )
                            .into_any_element()
                    });
                    layer.layout_as_root(viewport.map(Into::into), window, cx);
                    window.defer_draw(layer, Point::default(), 1, None);
                },
                |_, _, _, _| (),
            )
            .absolute()
            .inset_0(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 内容撑满上限时面板占据的矩形。
    fn panel(x: f32, y: f32, window: (f32, f32), preferred: (f32, f32)) -> Bounds<Pixels> {
        let target = Bounds::new(point(px(x), px(y)), size(px(200.), px(44.)));
        let placed = place(
            target,
            size(px(window.0), px(window.1)),
            size(px(preferred.0), px(preferred.1)),
        );
        Bounds::from_anchor_and_size(placed.corner, placed.at, placed.size)
    }

    fn rect(x: f32, y: f32, width: f32, height: f32) -> Bounds<Pixels> {
        Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
    }

    #[test]
    fn opens_below_the_trigger_when_there_is_room() {
        let bounds = panel(240., 200., (1280., 800.), (420., 360.));
        assert_eq!(bounds, rect(240., 248., 420., 360.));
    }

    #[test]
    fn lines_up_with_the_trigger_edge_that_has_room_across_the_window() {
        // 右侧的按钮与面板右对齐，不伸出所在卡片。
        let bounds = panel(960., 200., (1280., 800.), (420., 360.));
        assert_eq!(bounds, rect(740., 248., 420., 360.));
    }

    #[test]
    fn flips_above_a_trigger_near_the_bottom_of_the_window() {
        let bounds = panel(240., 700., (1280., 800.), (420., 360.));
        assert_eq!(bounds, rect(240., 336., 420., 360.));
    }

    #[test]
    fn shrinks_into_the_larger_side_without_covering_the_trigger_or_caption() {
        let low = panel(240., 420., (720., 800.), (420., 500.));
        assert_eq!(low, rect(240., 48., 420., 368.));
        let high = panel(240., 300., (720., 800.), (420., 500.));
        assert_eq!(high, rect(240., 348., 420., 444.));
    }

    #[test]
    fn stays_inside_a_window_narrower_than_the_panel() {
        let bounds = panel(64., 200., (720., 800.), (900., 360.));
        assert_eq!(bounds.size.width, px(704.));
    }

    #[test]
    fn covers_the_trigger_rather_than_squash_the_content_to_a_sliver() {
        let bounds = panel(240., 200., (668., 480.), (420., 600.));
        assert_eq!(bounds, rect(20., 48., 420., 424.));
    }

    #[test]
    fn closing_keeps_the_page_unless_the_layout_hid_more_of_the_trigger() {
        let window = size(px(1280.), px(800.));
        let list = rect(240., 100., 1000., 600.);
        let at = |y: f32| Clipped::new(rect(900., y, 200., 44.), list, window);
        // 贴着上下沿，或被裁掉一部分甚至全部，只要还在原处就不滚动。
        for y in [100., 103., 656., 78., 678., 40., 900.] {
            assert!(at(y).stays(at(y)), "{y}");
        }
        assert_eq!(at(78.).hidden, px(22.));
        assert_eq!(at(678.).hidden, px(22.));
        assert_eq!(at(900.).hidden, px(44.));
        // 内容变化把按钮推出去，或窗口变化后它仍露不全，都要重新露出。
        assert!(!at(690.).stays(at(656.)));
        let short = Clipped {
            window: size(px(1280.), px(480.)),
            ..at(678.)
        };
        assert!(!short.stays(at(678.)));
        // 露全了就不必再动。
        assert!(at(300.).stays(at(678.)));
        let whole = Clipped {
            window: short.window,
            ..at(300.)
        };
        assert!(whole.stays(at(678.)));
    }

    #[test]
    fn a_trigger_left_outside_a_resized_window_still_gets_a_usable_panel() {
        for y in [-300., 1200.] {
            let bounds = panel(240., y, (720., 800.), (420., 900.));
            assert_eq!(bounds, rect(240., 48., 420., 744.), "trigger at {y}");
        }
    }
}
