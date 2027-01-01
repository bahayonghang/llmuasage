//! Controls on the opaque reading sheet. They share the shell's Sky roles.
use gpui::{
    App, AppContext, AvailableSpace, Bounds, Div, Element, ElementId, FocusHandle, FontWeight,
    GlobalElementId, InspectorElementId, LayoutId, Pixels, Role, Stateful, Window, accesskit,
    canvas, div, fill, prelude::*, px, rgb, size,
};

use super::Sky;

/// Pan a long identifier without moving its row's value or changing the filter.
pub(super) fn scroll_identifier(scroll: &gpui::ScrollHandle, key: &str) -> bool {
    let mut offset = scroll.offset();
    match key {
        "left" => offset.x += px(80.),
        "right" => offset.x -= px(80.),
        "home" => offset.x = px(0.),
        "end" => offset.x = -scroll.max_offset().x,
        _ => return false,
    }
    scroll.set_offset(offset);
    true
}

/// Reveal a nested control when focus or layout changes. Keep wheel/trackpad
/// scrolling free while focus stays on the same item. GPUI's scroll_to_item
/// covers direct children only, so use the measured bounds of wrapped options.
#[derive(Default)]
pub(super) struct Reveal {
    last: Option<(FocusHandle, gpui::Size<Pixels>, crate::theme::Metrics)>,
    kept: Option<FocusHandle>,
    changed: bool,
}

impl Reveal {
    pub(super) fn update(&mut self, window: &Window, cx: &App, metrics: crate::theme::Metrics) {
        let focus = window
            .focused(cx)
            .map(|f| (f, window.viewport_size(), metrics));
        let kept = self.kept.take().is_some_and(|f| f.is_focused(window));
        self.changed = self.last != focus && !kept;
        self.last = focus;
    }

    /// `focus` is about to take the focus without moving the page.
    pub(super) fn keep(&mut self, focus: &FocusHandle) {
        self.kept = Some(focus.clone());
    }

    /// 布局改变了滚动位置，下一帧重新核对焦点是否可见。
    pub(super) fn again(&mut self) {
        self.last = None;
    }

    pub(super) fn targets(&self, focus: &FocusHandle) -> bool {
        self.changed
            && self
                .last
                .as_ref()
                .is_some_and(|(current, ..)| current == focus)
    }

    pub(super) fn child(parent: Div, index: Option<usize>, scroll: &gpui::ScrollHandle) -> Div {
        let Some(index) = index else { return parent };
        let scroll = scroll.clone();
        parent.on_children_prepainted(move |children, window, _| {
            let Some(bounds) = children.get(index) else {
                return;
            };
            bring(&scroll, *bounds, window);
        })
    }
}

/// Scrolls just far enough to show the whole of `bounds` after this frame.
fn bring(scroll: &gpui::ScrollHandle, bounds: Bounds<Pixels>, window: &Window) {
    let viewport = scroll.bounds();
    // Keep the two-pixel ring clear of fractional DPI rounding at
    // either edge of the nested scroll viewport.
    let margin = px(4.);
    let delta =
        if bounds.top() < viewport.top() + margin || bounds.size.height > viewport.size.height {
            viewport.top() + margin - bounds.top()
        } else if bounds.bottom() > viewport.bottom() - margin {
            viewport.bottom() - margin - bounds.bottom()
        } else {
            return;
        };
    let scroll = scroll.clone();
    let mut offset = scroll.offset();
    offset.y += delta;
    window.on_next_frame(move |window, _| {
        scroll.set_offset(offset);
        window.refresh();
    });
}

/// Brings one control back into view on request, for example on each key it
/// handles. Unlike GPUI's `ScrollAnchor` it also works inside [`first_screen`],
/// and it leaves the page alone while the control is already visible.
#[derive(Clone)]
pub(super) struct Anchor {
    scroll: gpui::ScrollHandle,
    wanted: std::rc::Rc<std::cell::Cell<bool>>,
}

impl Anchor {
    pub(super) fn new(scroll: &gpui::ScrollHandle) -> Self {
        Self {
            scroll: scroll.clone(),
            wanted: Default::default(),
        }
    }

    pub(super) fn reveal(&self, window: &Window) {
        self.wanted.set(true);
        // A focus notification arrives while drawing, too late for that frame.
        window.on_next_frame(|window, _| window.refresh());
    }

    /// Place this inside the control, which must be positioned relatively.
    pub(super) fn mark(&self) -> impl IntoElement + use<> {
        let anchor = self.clone();
        canvas(
            move |bounds, window, _| {
                if anchor.wanted.take() {
                    bring(&anchor.scroll, bounds, window);
                }
            },
            |_, _, _, _| (),
        )
        .absolute()
        .inset_0()
    }
}

/// A scrolling page whose first screen shares its spare height with one block.
///
/// `first` fills the height of `page`, but never grows by more than `spare`
/// over its own height, which it keeps when the page is shorter. `rest` follows
/// it. The part of `first` with `flex_grow` takes the extra height. Everything
/// is settled in one frame, because the height of `page` decides its content.
pub(super) fn first_screen(
    page: Stateful<Div>,
    first: Div,
    rest: Div,
    spare: Pixels,
) -> impl IntoElement {
    // GPUI identifies elements by their path, so measure as if inside the page.
    let id = Element::id(&page).expect("a scrolling page has an ID");
    canvas(
        move |bounds, window, cx| {
            let width = bounds.size.width.into();
            let mut first = first.size_full().into_any_element();
            let least = window
                .with_id(id, |window| {
                    first.layout_as_root(size(width, AvailableSpace::MinContent), window, cx)
                })
                .height;
            let height = bounds.size.height.clamp(least, least + spare);
            let slot = canvas(
                move |slot, window, cx| {
                    first.prepaint_as_root(slot.origin, size(width, height.into()), window, cx);
                    first
                },
                |_, mut first, window, cx| first.paint(window, cx),
            )
            .w_full()
            .h(height);
            let mut page = page
                .size_full()
                .overflow_y_scroll()
                .child(slot)
                .child(rest)
                .into_any_element();
            page.prepaint_as_root(bounds.origin, bounds.size.map(Into::into), window, cx);
            page
        },
        |_, mut page, window, cx| page.paint(window, cx),
    )
    .flex_1()
    .min_h_0()
}

/// The text a pointer gets for a value shown in a shorter form. Give the same
/// text to assistive technology on the value itself.
pub(crate) struct Hint {
    text: gpui::SharedString,
    font: gpui::Font,
    sky: Sky,
}

impl Hint {
    pub(crate) fn tooltip(
        text: impl Into<gpui::SharedString>,
        font: gpui::Font,
        sky: Sky,
    ) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView {
        let text = text.into();
        move |_, cx| {
            let (text, font) = (text.clone(), font.clone());
            cx.new(|_| Self { text, font, sky }).into()
        }
    }
}

impl gpui::Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let sky = self.sky;
        // Keep the pointer and its shadow off the first characters.
        div().pt(px(16.)).pl(px(8.)).child(
            div()
                .font(self.font.clone())
                .text_size(crate::theme::type_size(14.))
                .line_height(crate::theme::type_size(24.))
                .text_color(rgb(sky.ink))
                .bg(rgb(sky.sheet))
                .border_1()
                .border_color(rgb(sky.control_edge))
                .rounded(px(8.))
                .px(px(8.))
                .py(px(4.))
                .child(self.text.clone()),
        )
    }
}

// Element-local handles disappear when Settings replaces the workspace.
// Keep each optional control's tab stop with the state that owns the control.
#[derive(Default)]
pub(super) struct TabStop(std::cell::OnceCell<FocusHandle>);

impl TabStop {
    pub(super) fn is_focused(&self, window: &Window) -> bool {
        self.0.get().is_some_and(|handle| handle.is_focused(window))
    }

    pub(super) fn handle(&self, order: isize, cx: &App) -> &FocusHandle {
        self.0
            .get_or_init(|| cx.focus_handle().tab_index(order).tab_stop(true))
    }
}

// Key by stable control identity, never by a translated label or data value.
// A picker owns its own collection so temporary choices die with the picker.
#[derive(Default)]
pub(super) struct CommandStops(
    std::cell::RefCell<std::collections::HashMap<(ElementId, isize), FocusHandle>>,
);

impl CommandStops {
    pub(super) fn focus(&self, id: impl Into<ElementId>, order: isize, cx: &App) -> FocusHandle {
        self.0
            .borrow_mut()
            .entry((id.into(), order))
            .or_insert_with(|| cx.focus_handle().tab_index(order).tab_stop(true))
            .clone()
    }

    pub(super) fn button(
        &self,
        cx: &App,
        id: impl Into<ElementId>,
        label: impl Into<gpui::SharedString>,
        order: isize,
        active: bool,
        sky: Sky,
    ) -> Stateful<Div> {
        let id = id.into();
        let focus = self.focus(id.clone(), order, cx);
        super::filters::action(id, label, order, active, sky).track_focus(&focus)
    }
}

impl Sky {
    pub(super) fn section(self, title: &'static str) -> Stateful<Div> {
        div()
            .id(title)
            .role(Role::Heading)
            .aria_level(2)
            .aria_label(title)
            .text_size(crate::theme::type_size(16.))
            .line_height(crate::theme::type_size(24.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(self.ink))
            .child(title)
    }

    pub(super) fn selection(
        self,
        id: &'static str,
        name: &'static str,
        role: Role,
        selected: bool,
        busy: bool,
    ) -> Stateful<Div> {
        self.selection_with_suffix(id, name, None, role, selected, busy)
    }

    pub(super) fn selection_with_suffix(
        self,
        id: &'static str,
        name: &'static str,
        suffix: Option<&'static str>,
        role: Role,
        selected: bool,
        busy: bool,
    ) -> Stateful<Div> {
        let tab = role == Role::Tab;
        // GPUI 按上次鼠标移动排版文字，却按当前命中绘制底色。键盘接管或
        // 布局移动时，用同一控件的绘制期命中切换字色，避免系统色对错位。
        let label = |text: &'static str| {
            if !self.high_contrast || selected || busy {
                return text.into_any_element();
            }
            div()
                .relative()
                .child(
                    div()
                        .text_color(rgb(self.ink))
                        .group_hover(id, |s| s.invisible())
                        .child(text),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .text_color(rgb(self.input))
                        .invisible()
                        .group_hover(id, |s| s.visible())
                        .child(text),
                )
                .into_any_element()
        };
        let active = (self.input, self.input_wash);
        let neutral = (self.ink, self.rail);
        let (hover_ink, hover_fill) = if selected { neutral } else { active };
        let (press_ink, press_fill) = if selected { active } else { neutral };
        div()
            .id(id)
            .accessibility_id(id)
            .role(role)
            .aria_label(name)
            .when(tab, |el| el.aria_selected(selected))
            .when(!tab, |el| el.aria_toggled(selected.into()))
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .h(self.metrics.target())
            .min_w(self.metrics.target())
            .px(px(8.))
            .border_2()
            .border_color(gpui::transparent_black())
            .rounded(px(4.))
            .when(selected, |el| {
                el.font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(self.input))
                    .when(!tab || self.high_contrast, |el| el.bg(rgb(self.input_wash)))
            })
            .when(busy, |el| {
                el.cursor_not_allowed()
                    .when(!selected || !self.high_contrast, |el| {
                        el.text_color(rgb(self.secondary))
                    })
            })
            .when(!busy, |el| {
                if self.high_contrast {
                    return el
                        .when(!selected, |el| el.group(id))
                        .hover(move |s| s.bg(rgb(self.input_wash)).rounded(px(10.)))
                        .active(|s| s.rounded(px(2.)));
                }
                el.hover(move |s| s.bg(rgb(hover_fill)).text_color(rgb(hover_ink)))
                    .active(move |s| {
                        s.bg(rgb(press_fill))
                            .text_color(rgb(press_ink))
                            .border_color(rgb(self.focus))
                    })
            })
            .focus(move |s| self.focus_outline(s))
            .child(label(name))
            .when_some(suffix, |el, text| el.child(label(text)))
            .when(selected && (tab || self.high_contrast), |el| {
                el.child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            window.paint_quad(
                                fill(bounds, window.text_style().color).corner_radii(px(2.)),
                            );
                        },
                    )
                    .absolute()
                    .h(px(3.))
                    .bottom(px(4.))
                    .when(tab, |line| line.left(px(8.)).right(px(8.)))
                    .when(!tab, |line| line.w(px(12.))),
                )
            })
    }

    pub(super) fn primary(
        self,
        id: &'static str,
        label: &'static str,
        focus: &FocusHandle,
    ) -> Stateful<Div> {
        // GPUI 0.3 排版时已写入字色，绘制时才按当前命中确定底色。
        // 各状态共用字色；高对比始终保留系统选中色对，用圆角反馈指针状态。
        let (text, fill, hover) = if self.high_contrast {
            (self.input, self.input_wash, self.input_wash)
        } else {
            (self.input_wash, self.input, self.ink)
        };
        div()
            .id(id)
            .role(Role::Button)
            .aria_label(label)
            .accessibility_id(id)
            .track_focus(focus)
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .min_w(self.metrics.target())
            .h(self.metrics.target())
            .px(px(12.))
            .bg(rgb(fill))
            .text_color(rgb(text))
            .rounded(px(4.))
            .border_2()
            .border_color(gpui::transparent_black())
            .when(self.high_contrast, |el| el.border_color(rgb(self.ink)))
            .hover(move |s| s.bg(rgb(hover)).rounded(px(10.)))
            .active(move |s| s.bg(rgb(fill)).rounded(px(2.)))
            .focus(move |s| self.filled_focus_outline(s))
            .child(label)
    }

    /// 实色填充控件的焦点框。常规主题的焦点框和填充同色，
    /// 给 2 px 边框内侧再留 2 px 实色间隔。
    pub(super) fn filled_focus_outline<S: gpui::Styled>(self, style: S) -> S {
        let outline = self.focus_outline(style);
        if self.high_contrast {
            return outline;
        }
        outline.shadow(vec![
            gpui::BoxShadow::new(px(0.), px(0.), rgb(self.sheet).into())
                .spread_radius(px(4.))
                .inset(),
        ])
    }
}

// GPUI 0.3.0 exposes neither disabled nor busy on Div. Preserve the exact
// painted bounds and ID. Busy controls keep existing focus but cannot activate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DisabledMark {
    Horizontal,
    DiagonalSlash,
}

fn disabled_slash_segment(bounds: Bounds<Pixels>) -> (gpui::Point<Pixels>, gpui::Point<Pixels>) {
    let inset = (bounds.size.width * 0.22)
        .min(bounds.size.height * 0.22)
        .max(px(10.));
    (
        gpui::point(bounds.left() + inset, bounds.top() + inset),
        gpui::point(bounds.right() - inset, bounds.bottom() - inset),
    )
}

pub(super) struct Unavailable(pub Stateful<Div>, pub bool);

impl Unavailable {
    fn pager_mark(icon_only: bool, high_contrast: bool) -> Option<DisabledMark> {
        if !high_contrast {
            None
        } else if icon_only {
            Some(DisabledMark::DiagonalSlash)
        } else {
            Some(DisabledMark::Horizontal)
        }
    }

    pub(super) fn inline_control(control: Stateful<Div>, sky: Sky) -> Self {
        let control = control.cursor_not_allowed().text_color(rgb(sky.secondary));
        let control = if sky.high_contrast {
            control.border_dashed().border_color(rgb(sky.secondary))
        } else {
            control
        };
        Self(control, false)
    }

    pub(super) fn pager(button: Stateful<Div>, busy: bool, icon_only: bool, sky: Sky) -> Self {
        let mark = Self::pager_mark(icon_only, sky.high_contrast);
        let button = button
            .cursor_not_allowed()
            .text_color(rgb(sky.secondary))
            .when_some(mark, |el, mark| {
                // 文字删除线覆盖不到画布箭头。文字按钮保留横线，纯图标按钮改用斜杠避免读成正常箭头。
                let el = el.relative();
                match mark {
                    DisabledMark::Horizontal => el.child(
                        div()
                            .absolute()
                            .left(px(10.))
                            .right(px(10.))
                            .h(px(2.))
                            .bg(rgb(sky.secondary)),
                    ),
                    DisabledMark::DiagonalSlash => {
                        let color = rgb(sky.secondary);
                        el.child(
                            canvas(
                                |_, _, _| (),
                                move |bounds, _, window, _| {
                                    let (start, end) = disabled_slash_segment(bounds);
                                    let mut path = gpui::PathBuilder::stroke(px(2.));
                                    path.move_to(start);
                                    path.line_to(end);
                                    if let Ok(path) = path.build() {
                                        window.paint_path(path, color);
                                    }
                                },
                            )
                            .absolute()
                            .inset_0(),
                        )
                    }
                }
            });
        Self(button, busy)
    }
}

impl Element for Unavailable {
    type RequestLayoutState = <Stateful<Div> as Element>::RequestLayoutState;
    type PrepaintState = <Stateful<Div> as Element>::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        Element::id(&self.0)
    }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        self.0.source_location()
    }
    fn a11y_role(&self) -> Option<Role> {
        Element::a11y_role(&self.0).or(Some(Role::Button))
    }
    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        self.0.write_a11y_info(node);
        node.set_disabled();
        if self.1 {
            node.set_busy();
        }
    }
    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.0.request_layout(id, inspector, window, cx)
    }
    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.0.prepaint(id, inspector, bounds, state, window, cx)
    }
    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.0
            .paint(id, inspector, bounds, state, prepaint, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_filled_control_keeps_its_focus_ring_apart_from_the_fill() {
        for light in [true, false] {
            let sky = Sky::new(light, false, None);
            let style = sky.filled_focus_outline(gpui::StyleRefinement::default());
            let backing = style.box_shadow.expect("focus separation");
            assert!(backing.iter().any(|s| s.inset && s.spread_radius >= px(4.)));
            assert_eq!(style.border_color, Some(rgb(sky.focus).into()));
            let plain = sky.focus_outline(gpui::StyleRefinement::default());
            assert!(plain.box_shadow.is_none());
        }
        let contrast = crate::platform::Contrast {
            background: 0,
            text: 0xffffff,
            highlight: 0xffffff,
            selected_text: 0,
        };
        let style = Sky::new(false, false, Some(contrast))
            .filled_focus_outline(gpui::StyleRefinement::default());
        assert_eq!(style.border_style, Some(gpui::BorderStyle::Dashed));
        assert_eq!(style.box_shadow.unwrap().len(), 1);
    }

    #[test]
    fn pager_mark_uses_slash_only_for_high_contrast_icon_only_buttons() {
        assert_eq!(Unavailable::pager_mark(true, false), None);
        assert_eq!(Unavailable::pager_mark(false, false), None);
        assert_eq!(
            Unavailable::pager_mark(false, true),
            Some(DisabledMark::Horizontal)
        );
        assert_eq!(
            Unavailable::pager_mark(true, true),
            Some(DisabledMark::DiagonalSlash)
        );
    }

    #[test]
    fn disabled_slash_segment_is_diagonal_and_inset_within_bounds() {
        let bounds = Bounds {
            origin: gpui::point(px(100.), px(200.)),
            size: gpui::size(px(44.), px(44.)),
        };
        let (start, end) = disabled_slash_segment(bounds);
        assert!(start.x > bounds.left() && start.y > bounds.top());
        assert!(end.x < bounds.right() && end.y < bounds.bottom());
        assert!(start.x < end.x && start.y < end.y);
        assert_eq!(start.x - bounds.left(), px(10.));
        assert_eq!(start.y - bounds.top(), px(10.));
        assert_eq!(bounds.right() - end.x, px(10.));
        assert_eq!(bounds.bottom() - end.y, px(10.));
    }
}
