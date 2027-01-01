use gpui::{
    AnyElement, Context, Div, FontWeight, KeyDownEvent, Role, Stateful, Window, div, prelude::*,
    px, rgb, text,
};

use super::{
    Category, Field, Form, Pane, Preferences, Row, Save, Sky, Workbench,
    catalog::{self, DetailSlot},
    controls::{FocusScroll, SegmentedSpec, segmented_control, setting_card},
    flow::{Aim, Flow, Follow, INSET},
    live_status,
    reading::FontKind,
    search_label,
};
use crate::{platform::Appearance, theme::Chrome, workbench::icon::Icon};

fn hint(button: Stateful<Div>, label: &'static str, cx: &Context<Workbench>) -> Stateful<Div> {
    button.on_hover(cx.listener(move |view, hovered: &bool, _, cx| {
        if let Some(pane) = &mut view.settings {
            if *hovered {
                pane.hint = Some(label);
            } else if pane.hint == Some(label) {
                pane.hint = None;
            }
            cx.notify();
        }
    }))
}

fn setting_row_hover_style(chrome: Chrome, style: gpui::StyleRefinement) -> gpui::StyleRefinement {
    if chrome.sky.high_contrast {
        return style.rounded(px(12.)).border_color(rgb(chrome.sky.focus));
    }
    // Keep foreground ink intact to avoid GPUI 0.3 layout-vs-paint hover desync.
    style.bg(chrome.hover_wash)
}

impl Pane {
    fn search_bar(&self, chrome: Chrome, p: Preferences, cx: &Context<Workbench>) -> Div {
        div()
            .flex()
            .items_center()
            .flex_shrink_0()
            .gap(px(4.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                        let Some(pane) = &view.settings else { return };
                        let field = pane.search.read(cx);
                        if event.keystroke.key == "enter"
                            && !field.composing()
                            && pane.searching(cx)
                            && let Some(&row) = view.search_hits(&field.value).first()
                        {
                            view.jump_to_setting(row, window, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(Field::view(&self.search, chrome.sky)),
            )
            .when(!self.search.read(cx).value.is_empty(), |bar| {
                let clear = p.tr("清空搜索", "Clear search");
                bar.child(
                    hint(
                        chrome.button("clear-search", clear, Icon::Close, true),
                        clear,
                        cx,
                    )
                    .track_focus(&self.clear_search)
                    .on_click(cx.listener(|view, _, window, cx| {
                        if let Some(pane) = &mut view.settings {
                            pane.clear(window, cx);
                        }
                        view.search_settings(window, cx);
                    })),
                )
            })
    }

    fn rail(&self, chrome: Chrome, p: Preferences, narrow: bool, cx: &Context<Workbench>) -> Div {
        let back = p.tr("返回", "Back");
        let mut rail = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(chrome.sky.metrics.rail(narrow))
            .px(chrome.sky.metrics.px(if narrow { 4. } else { 8. }))
            .pt(px(4.))
            .gap(px(8.))
            .bg(chrome.strip)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        hint(
                            chrome.button("settings-back", back, Icon::Back, true),
                            back,
                            cx,
                        )
                        .track_focus(&self.back)
                        .aria_keyshortcuts("Alt+ArrowLeft Escape")
                        .on_click(
                            cx.listener(|view, _, window, cx| view.back_settings(window, cx)),
                        ),
                    )
                    .when(!narrow, |header| {
                        header.child(
                            div()
                                .rounded(px(4.))
                                .px(px(8.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(crate::theme::type_size(16.))
                                .child(text!(p.tr("设置", "Settings"))),
                        )
                    }),
            );
        if narrow {
            let name = search_label(p);
            rail = rail.child(
                hint(
                    chrome.button("search-settings", name, Icon::Search, true),
                    name,
                    cx,
                )
                .track_focus(&self.trigger)
                .aria_keyshortcuts("Control+F")
                .on_click(cx.listener(|view, _, window, cx| view.search_settings(window, cx))),
            );
        } else {
            rail = rail.child(self.search_bar(chrome, p, cx));
        }
        let categories = Category::ALL.map(|category| {
            let (id, icon) = category.identity();
            let selected = !self.searching(cx) && self.category == category;
            let label = category.label(p);
            chrome
                .selectable_button(id, label, icon, narrow, selected)
                .when(narrow, |button| hint(button, label, cx))
                .relative()
                .w_full()
                .role(Role::Tab)
                .aria_selected(selected)
                .track_focus(&self.categories[category as usize])
                .when(!narrow, |el| el.justify_start().px(px(12.)))
                .child(chrome.active_marker(selected))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.select_category(category, window, cx)
                }))
        });
        rail.child(
            div()
                .id("settings-categories")
                .role(Role::TabList)
                .aria_label(p.tr("设置分类", "Settings categories"))
                .flex_1()
                .min_h_0()
                .pt(px(8.))
                .overflow_y_scroll()
                .track_scroll(&self.category_scroll)
                .children(categories),
        )
    }
}

impl Workbench {
    fn preference_warning(&self, sky: Sky, flow: Flow, cx: &Context<Self>) -> Div {
        let p = self.prefs;
        let pane = self.settings.as_ref().unwrap();
        let order = super::RECOVER_ORDER;
        let recover = pane.actions.focus("recover-preferences", order, cx);
        let (message, label) = if p.damaged {
            (p.tr("偏好只读。请修复 desktop.json 后重新读取。更改仅本次生效。",
                  "Read-only. Repair desktop.json and read it again. Changes apply to this session only."),
             p.tr("重新读取", "Read again"))
        } else if self.schedule_conflict {
            (
                if self.save_failed {
                    p.tr(
                        "计划已在别处更改，定时同步已暂停。请先重新读取，再重试保存其他更改。",
                        "Schedule changed elsewhere. Scheduled sync is paused. Read again, then retry saving other changes.",
                    )
                } else {
                    p.tr(
                        "计划已在别处更改，定时同步已暂停。请重新读取并核对联网授权。",
                        "Schedule changed elsewhere. Scheduled sync is paused. Read again and check network permissions.",
                    )
                },
                p.tr("重新读取", "Read again"),
            )
        } else {
            (
                if self.schedule_draft.pending.is_some() {
                    p.tr(
                        "计划未保存，定时同步已暂停。请检查目录写入权限并重试保存。",
                        "Schedule not saved. Scheduled sync is paused. Check folder permissions and retry saving.",
                    )
                } else {
                    p.tr(
                        "保存失败，更改仅本次生效。请检查目录写入权限。",
                        "Changes apply to this session only. Check folder permissions.",
                    )
                },
                p.tr("重试保存", "Retry saving"),
            )
        };
        div()
            .w_full()
            .max_w(flow.width + sky.metrics.gap(INSET) * 2.)
            .flex()
            .items_center()
            .flex_shrink_0()
            .gap(px(12.))
            .px(sky.metrics.gap(INSET))
            .py(px(12.))
            .child(Icon::Warning.draw())
            .child(div().flex_1().min_w_0().child(
                live_status("preference-warning", message).accessibility_id("preference-warning"),
            ))
            .child(
                super::super::filters::action("recover-preferences", label, order, false, sky)
                    .track_focus(&recover)
                    .accessibility_id("recover-preferences")
                    .on_click(cx.listener(|view, _, window, cx| {
                        if let Some(pane) = &view.settings {
                            // This action disappears on success. Preserve keyboard routing.
                            window.focus(&pane.back, cx);
                        }
                        if view.prefs.damaged || view.schedule_conflict {
                            let _ = view.save.try_send(Save::Reread);
                        } else {
                            view.save_preferences(Vec::new());
                        }
                    })),
            )
    }

    pub(in crate::workbench) fn settings_panel(
        &self,
        chrome: Chrome,
        appearance: Appearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.prefs;
        let sky = chrome.sky;
        let pane = self.settings.as_ref().unwrap();
        let width = window.viewport_size().width;
        let narrow = sky.metrics.narrow(width);
        let stack = width - sky.metrics.rail(narrow) < sky.metrics.text(540.);
        let searching = pane.searching(cx);
        let mut flow = Flow::in_window(width, sky.metrics);
        if searching {
            flow = flow.single(sky.metrics);
        }
        // 卡片内的控件按卡片自己的宽度决定是否换到标题下方。
        let stacked = flow.card(sky.metrics) + sky.metrics.gap(INSET) * 2. < sky.metrics.text(540.);
        // 搜索结果和分类页共用各行的焦点，GPUI 又只为每个焦点保存一份次序，因此逐帧重设。
        for row in Row::ALL {
            let (order, stops) = row.stop(searching);
            let _ = pane.rows[row as usize]
                .clone()
                .tab_index(order)
                .tab_stop(stops);
        }
        let query = &pane.search.read(cx).value;
        let title = if searching {
            p.tr("搜索结果", "Search results")
        } else {
            pane.category.label(p)
        };
        let scroll = if searching {
            &pane.results
        } else {
            &pane.scroll[pane.category as usize]
        };
        if let Some(index) = pane
            .categories
            .iter()
            .position(|focus| self.reveal.targets(focus))
        {
            pane.category_scroll.scroll_to_item(index);
        }
        let groups = if searching {
            let results = self.search_hits(query).into_iter().map(|row| {
                let result = self.search_result(row, appearance, chrome, stacked, cx);
                (DetailSlot::Row(row), result.into_any_element())
            });
            [results.collect(), Vec::new()]
        } else {
            self.category_entries(pane.category, appearance, chrome, flow.columns, stacked, cx)
        };
        // 控件随回执或冲突消失时，只接替仍停在它上面的焦点。
        if let Some(form) = pane.stops.lost(window.focused(cx).as_ref()) {
            window.focus(&self.form_fallback(pane, form, cx), cx);
            // 绘制途中改焦点不会自动补一帧，定位要等下一帧。
            window.on_next_frame(|window, _| window.refresh());
        }
        pane.stops.finish();
        let empty = groups.iter().all(Vec::is_empty);
        let (mut aim, mut pivot) = (Aim::None, None);
        for (index, (slot, _)) in groups.iter().flatten().enumerate() {
            let Some(target) = pane.slot_focus(*slot, cx) else {
                continue;
            };
            let row = match *slot {
                DetailSlot::Row(row) => Some(row),
                _ => None,
            };
            // 字体行由字体选择器自己滚动到可见处。
            let picker = row.is_some_and(|row| FontKind::of(row).is_some());
            if !searching && row.is_some() && pane.jump == row && pane.landing.get() {
                aim = Aim::Top(index);
                pane.landing
                    .set(pane.loading() && target.is_focused(window));
            } else if self.reveal.targets(&target) && (searching || !picker) {
                aim = Aim::Visible(index);
            }
            if row.is_some_and(|row| self.font_picker_open(row)) {
                pivot = Some(index);
            }
        }
        let follow = Follow {
            scroll: scroll.clone(),
            // 搜索结果不换列，也不必记住位置。
            place: if searching {
                Default::default()
            } else {
                pane.places[pane.category as usize].clone()
            },
            aim,
            pivot,
        };
        let view = cx.weak_entity();
        let groups = groups.map(|group| group.into_iter().map(|(_, element)| element).collect());
        let cards = flow.arrange(groups, follow, sky.metrics, move |_, cx| {
            let _ = view.update(cx, |view, cx| {
                view.reveal.again();
                cx.notify();
            });
        });
        let list = div()
            .id("settings-list")
            .accessibility_id("settings-list")
            .role(Role::Group)
            .aria_label(p.tr("设置选项", "Settings options"))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(scroll)
            // 左侧分隔线占去的一像素从内边距里扣，卡片与标题左对齐。
            .pl(sky.metrics.gap(INSET) - px(1.))
            .pr(sky.metrics.gap(INSET))
            .py(sky.metrics.gap(16.))
            .when(empty, |el| {
                el.child(live_status(
                    "no-preferences",
                    p.tr(
                        "未找到匹配设置。请试试其他关键词。",
                        "No matching settings. Try another term.",
                    ),
                ))
            })
            .when(!empty, |el| el.child(cards));
        let detail = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .min_h(sky.metrics.target().max(px(48.)))
                    .px(sky.metrics.gap(20.))
                    .pb(sky.metrics.gap(8.))
                    .bg(chrome.strip)
                    .gap(sky.metrics.gap(8.))
                    .justify_between()
                    .when(
                        stack
                            && narrow
                            && (pane.show_search
                                || searching
                                || pane.search.read(cx).focus.is_focused(window)),
                        |el| el.flex_col().items_start(),
                    )
                    .child(chrome.heading(title))
                    .when(
                        narrow
                            && (pane.show_search
                                || searching
                                || pane.search.read(cx).focus.is_focused(window)),
                        |el| {
                            el.child(
                                div()
                                    .when(stack, |el| el.w_full())
                                    .when(!stack, |el| el.flex_1())
                                    .min_w_0()
                                    .child(pane.search_bar(chrome, p, cx)),
                            )
                        },
                    ),
            )
            .child(
                div()
                    .id("settings-sheet")
                    .accessibility_id("settings-sheet")
                    .role(Role::Group)
                    .aria_label(p.tr("设置内容", "Settings content"))
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .flex_1()
                    .bg(chrome.content)
                    .border_t_1()
                    .border_l_1()
                    .border_color(rgb(sky.divider))
                    .rounded_tl(px(8.))
                    .when(
                        p.damaged || self.schedule_conflict || self.save_failed,
                        |el| el.child(self.preference_warning(sky, flow, cx)),
                    )
                    .child(list),
            );
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(pane.rail(chrome, p, narrow, cx))
            .child(detail)
    }

    pub(super) fn setting_summary(&self, row: Row) -> String {
        let p = self.prefs;
        if row == Row::Schedule && self.schedule_conflict {
            return p.tr("已暂停", "Paused").to_owned();
        }
        if row == Row::NumberFont && self.reading.number_font.is_none() {
            return format!("{} · {}", p.tr("自动", "Auto"), self.numbers);
        }
        row.summary(
            p,
            self.auto_refresh_ms,
            &self.reading,
            self.selected_schedule(),
        )
    }

    fn search_hits(&self, query: &str) -> Vec<Row> {
        catalog::search(query, |row| self.matches_setting(row, query))
    }

    /// 当前分类的左右两组内容，先后就是 Tab 先后。
    fn category_entries(
        &self,
        category: Category,
        appearance: Appearance,
        chrome: Chrome,
        columns: bool,
        stack: bool,
        cx: &Context<Self>,
    ) -> [Vec<(DetailSlot, AnyElement)>; 2] {
        if category == Category::Appearance {
            return [
                self.appearance_entries(chrome, appearance, columns, stack, cx),
                self.typography_entries(chrome, stack, cx),
            ];
        }
        category.groups().map(|rows| {
            let rows = rows.iter().map(|&row| {
                let card = match row.form() {
                    Some(form) => self.form_card(row, form, chrome, stack, cx),
                    None => self.setting_row(row, chrome, stack, cx),
                };
                (DetailSlot::Row(row), card.into_any_element())
            });
            rows.collect()
        })
    }

    pub(super) fn setting_row(
        &self,
        row: Row,
        chrome: Chrome,
        stack: bool,
        cx: &Context<Self>,
    ) -> Div {
        let sky = chrome.sky;
        let pane = self.settings.as_ref().unwrap();
        let p = self.prefs;
        let highlighted = pane.jump == Some(row) && pane.highlight.is_some();
        let (id, icon) = row.identity();
        let title = row.title(p);
        let description = row.description(p);
        let stack_inline = stack || row == Row::Scale;
        let summary = self.setting_summary(row);
        let font = FontKind::of(row);
        let picker = if let Some(kind) = font {
            self.font_button(kind, sky, cx).into_any_element()
        } else if row == Row::Size {
            super::controls::stepper_control(
                super::controls::StepperSpec {
                    id: "text-size-stepper",
                    dec_label: p.tr("减小字号", "Decrease text size"),
                    inc_label: p.tr("增大字号", "Increase text size"),
                    value_number: self.reading.text_size.to_string().into(),
                    value_unit: "px",
                    can_dec: self.reading.text_size > super::catalog::SIZES[0],
                    can_inc: self.reading.text_size
                        < super::catalog::SIZES[super::catalog::SIZES.len() - 1],
                    base_order: row.order() + 1,
                },
                &pane.actions,
                FocusScroll {
                    reveal: &self.reveal,
                    scroll: &pane.scroll[row.category() as usize],
                },
                sky,
                cx,
                |view, delta, window, cx| {
                    let min = super::catalog::SIZES[0];
                    let max = super::catalog::SIZES[super::catalog::SIZES.len() - 1];
                    let next = (i16::from(view.reading.text_size) + i16::from(delta))
                        .clamp(i16::from(min), i16::from(max)) as u8;
                    if let Some(index) = super::catalog::SIZES.iter().position(|&s| s == next)
                        && next != view.reading.text_size
                    {
                        view.choose(Row::Size, index, &format!("{next} px"), window, cx);
                    }
                },
            )
            .into_any_element()
        } else {
            let choices = row.choices(p);
            let selected = match row {
                Row::Language => usize::from(p.english),
                Row::Refresh => crate::prefs::REFRESH_INTERVALS_MS
                    .iter()
                    .position(|&ms| ms == self.auto_refresh_ms)
                    .unwrap_or(0),
                Row::Scale => super::catalog::SCALES
                    .iter()
                    .position(|&s| s == self.reading.ui_scale)
                    .unwrap_or(2),
                Row::Density => self.reading.density as usize,
                _ => 0,
            };
            segmented_control(
                SegmentedSpec {
                    id,
                    labels: &choices,
                    selected,
                    base_order: row.order() + 1,
                },
                &pane.actions,
                FocusScroll {
                    reveal: &self.reveal,
                    scroll: &pane.scroll[row.category() as usize],
                },
                sky,
                cx,
                move |view, index, window, cx| {
                    if let Some(choice) = row.choices(view.prefs).get(index) {
                        view.choose(row, index, choice, window, cx);
                    }
                },
            )
            .into_any_element()
        };
        setting_card(chrome, highlighted).child(
            div()
                .id((id, 0usize))
                .accessibility_id(if font.is_some() {
                    format!("{id}-row")
                } else {
                    id.to_owned()
                })
                .role(Role::Group)
                .aria_label(match row.shortcut() {
                    Some((key, _)) => format!("{title} · {key} · {summary}"),
                    None => format!("{title} · {summary}"),
                })
                // 字体行只有按钮一个焦点，搜索跳转和关闭浮层都落在它上面。
                .when(font.is_none(), |el| {
                    el.track_focus(&pane.rows[row as usize])
                        .focus(move |s| sky.focus_outline(s))
                })
                .when_some(row.shortcut(), |el, (_, keys)| el.aria_keyshortcuts(keys))
                .flex()
                .when(stack_inline, |el| el.flex_col().items_start())
                .when(!stack_inline, |el| el.items_center())
                .gap(sky.metrics.gap(8.))
                .p(sky.metrics.gap(12.))
                .min_h(sky.metrics.px(64.).max(px(64.)))
                .rounded(px(6.))
                .border_2()
                .border_color(gpui::transparent_black())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        // 堆叠时主轴是竖直的，宽度要另行限定，长说明才会换行。
                        .when(stack_inline, |el| el.w_full().flex_none())
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(icon.sized(sky.metrics.px(18.)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(12.))
                                        .flex_wrap()
                                        .items_center()
                                        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                                        .when_some(row.shortcut(), |el, (key, _)| el.child(key)),
                                )
                                .child(div().text_color(rgb(sky.secondary)).child(description))
                                .when_some(
                                    font.and_then(|kind| self.font_notice(kind)),
                                    |el, message| el.child(text!(message)),
                                ),
                        ),
                )
                .child(picker),
        )
    }

    /// 业务表单直接显示。表单自成一个 Tab 分组，主机和目录再多也不会与其他表单交错。
    fn form_card(
        &self,
        row: Row,
        form: Form,
        chrome: Chrome,
        stack: bool,
        cx: &Context<Self>,
    ) -> Div {
        let sky = chrome.sky;
        let pane = self.settings.as_ref().unwrap();
        let p = self.prefs;
        let highlighted = pane.jump == Some(row) && pane.highlight.is_some();
        let (id, icon) = row.identity();
        let title = row.title(p);
        let summary = self.setting_summary(row);
        let header = div()
            .id(id)
            .accessibility_id(id)
            .role(Role::Group)
            .aria_label(format!("{title} · {summary}"))
            .track_focus(&pane.rows[row as usize])
            .flex()
            .items_center()
            .gap(px(12.))
            .p(sky.metrics.gap(12.))
            .rounded(px(6.))
            .border_2()
            .border_color(gpui::transparent_black())
            .focus(move |s| sky.focus_outline(s))
            .child(icon.sized(sky.metrics.px(18.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(
                        div()
                            .text_color(rgb(sky.secondary))
                            .child(row.description(p)),
                    )
                    .child(text!(summary)),
            );
        let body = match form {
            Form::Sources => self.source_list(pane, sky, stack, cx),
            Form::Ssh => self.ssh_list(pane, sky, stack, cx),
            Form::Sync => self.sync_form(pane, sky, cx),
            Form::Schedule => self.schedule_form(pane, sky, cx),
            Form::Quota => self.quota_settings(pane, sky, cx),
        };
        setting_card(chrome, highlighted)
            .tab_index(row.order())
            .tab_group()
            .child(header)
            .child(
                div()
                    .mx(sky.metrics.gap(12.))
                    .pt(sky.metrics.gap(12.))
                    .pb(sky.metrics.gap(12.))
                    .border_t_1()
                    .border_color(rgb(sky.divider))
                    .child(body),
            )
    }

    /// 搜索结果只列出设置和所在分类，点击后跳到对应位置。
    fn search_result(
        &self,
        row: Row,
        actual: Appearance,
        chrome: Chrome,
        stack: bool,
        cx: &Context<Self>,
    ) -> Div {
        let sky = chrome.sky;
        let pane = self.settings.as_ref().unwrap();
        let p = self.prefs;
        let (id, icon) = row.identity();
        let title = row.title(p);
        let description = row.description(p);
        let summary = self.setting_summary(row);
        let value = row.category().label(p);
        let below = stack || row.form().is_some() || FontKind::of(row).is_some();
        let header = div()
            .id(id)
            .accessibility_id(id)
            .role(Role::Button)
            // The Windows AccessKit adapter may leave AcceleratorKey and
            // HelpText empty. Include visible shortcuts in the UIA name too.
            .aria_label(match row.shortcut() {
                Some((key, _)) => format!("{title} · {key} · {summary}"),
                None => title.to_owned(),
            })
            .aria_value(summary.clone())
            .aria_description(format!(
                "{description} {summary} {}",
                row.shortcut().map_or("", |(label, _)| label)
            ))
            .track_focus(&pane.rows[row as usize])
            .flex()
            .items_center()
            .gap(sky.metrics.gap(8.))
            .p(sky.metrics.gap(12.))
            .min_h(sky.metrics.px(64.).max(px(64.)))
            .rounded(px(6.))
            .border_2()
            .border_color(gpui::transparent_black())
            .hover(move |s| setting_row_hover_style(chrome, s))
            .active(move |s| s.border_color(rgb(sky.focus)))
            .focus(move |s| sky.focus_outline(s))
            .on_click(cx.listener(move |view, _, window, cx| view.jump_to_setting(row, window, cx)))
            .child(icon.sized(sky.metrics.px(18.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .gap(px(12.))
                            .flex_wrap()
                            .items_center()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                            .when_some(row.shortcut(), |el, (key, _)| el.child(key)),
                    )
                    .child(div().text_color(rgb(sky.secondary)).child(description))
                    .when(below, |el| el.child(div().child(value)))
                    .when_some(
                        FontKind::of(row).and_then(|kind| self.font_notice(kind)),
                        |el, message| el.child(text!(message)),
                    )
                    .when(row == Row::Material, |el| {
                        el.child(text!(super::appearance::material_status_summary(p, actual)))
                    }),
            )
            .when_some(row.shortcut(), |el, (_, keys)| el.aria_keyshortcuts(keys))
            .when(!below, |el| el.child(value))
            .child(Icon::Next.sized(sky.metrics.px(18.)));
        setting_card(chrome, false).child(header)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{Contrast, EffectiveMaterial};

    #[test]
    fn setting_row_hover_keeps_text_colour_intact_and_protects_high_contrast() {
        for light in [false, true] {
            let chrome = Sky::new(light, false, None).chrome(EffectiveMaterial::Mica, 50);
            let hovered = setting_row_hover_style(chrome, gpui::StyleRefinement::default());
            assert_eq!(hovered.background, Some(chrome.hover_wash.into()));
            assert!(hovered.text.color.is_none());
        }
        for (background, text) in [(0, 0xffffff), (0xffffff, 0)] {
            let chrome = Sky::new(
                false,
                false,
                Some(Contrast {
                    background,
                    text,
                    highlight: text,
                    selected_text: background,
                }),
            )
            .chrome(EffectiveMaterial::Solid, 50);
            let hovered = setting_row_hover_style(chrome, gpui::StyleRefinement::default());
            assert!(hovered.background.is_none());
            assert!(hovered.text.color.is_none());
            assert_eq!(hovered.border_color, Some(rgb(chrome.sky.focus).into()));
            assert_eq!(
                hovered.corner_radii.top_left,
                Some(gpui::AbsoluteLength::Pixels(px(12.)))
            );
        }
    }
}
