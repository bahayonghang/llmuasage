use gpui::{
    AnyElement, Context, Div, FontWeight, KeyDownEvent, Role, Stateful, Toggled, Window, div,
    prelude::*, px, rgb, text,
};

use super::{
    Category, Field, Pane, Preferences, Row, Save, Sky, Workbench,
    catalog::DetailSlot,
    controls::{FocusScroll, SegmentedSpec, segmented_control, setting_card},
    live_status, search_label,
};
use crate::workbench::controls::Reveal;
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
                            && let Some(row) = Row::ALL
                                .into_iter()
                                .find(|row| view.matches_setting(*row, &field.value))
                        {
                            view.reveal_setting(row, window, cx);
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
    fn preference_warning(&self, sky: Sky, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = self.prefs;
        let pane = self.settings.as_ref().unwrap();
        let order = super::RECOVER_ORDER;
        let recover = pane.actions.focus("recover-preferences", order, cx);
        // 保存回执和到期核对都可能移除计划控件，只接替仍在这些控件上的焦点。
        if self.schedule_conflict
            && pane.expanded == Some(Row::Schedule)
            && pane.schedule_has_focus(p, window, cx)
        {
            window.focus(&recover, cx);
        }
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
            .max_w(sky.metrics.px(980.))
            .flex()
            .items_center()
            .flex_shrink_0()
            .gap(px(12.))
            .p(px(12.))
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
        let entries: Vec<(DetailSlot, AnyElement)> =
            if !searching && pane.category == Category::Appearance {
                let mut combined = self.appearance_entries(chrome, appearance, stack, cx);
                combined.extend(self.typography_entries(chrome, appearance, stack, cx));
                combined
            } else {
                Row::ALL
                    .into_iter()
                    .filter(|r| {
                        if searching {
                            self.matches_setting(*r, query)
                        } else {
                            r.category() == pane.category
                        }
                    })
                    .map(|row| {
                        (
                            DetailSlot::Row(row),
                            self.setting_row(row, appearance, chrome, stack, cx)
                                .into_any_element(),
                        )
                    })
                    .collect()
            };
        let mut visible = pane.visible.borrow_mut();
        visible.clear();
        let mut list_items = Vec::with_capacity(entries.len());
        for (index, (slot, element)) in entries.into_iter().enumerate() {
            visible.push(slot);
            if let DetailSlot::Row(row) = slot
                && self.reveal.targets(&pane.rows[row as usize])
            {
                if !searching && (pane.expanded == Some(row) || pane.jump == Some(row)) {
                    scroll.scroll_to_top_of_item(index);
                } else {
                    scroll.scroll_to_item(index);
                }
            }
            list_items.push(element);
        }
        drop(visible);
        let list = div()
            .id("settings-list")
            .accessibility_id("settings-list")
            .role(Role::Group)
            .aria_label(p.tr("设置选项", "Settings options"))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(scroll)
            .px(sky.metrics.gap(20.))
            .py(sky.metrics.gap(16.))
            .when(list_items.is_empty(), |el| {
                el.child(live_status(
                    "no-preferences",
                    p.tr(
                        "未找到匹配设置。请试试其他关键词。",
                        "No matching settings. Try another term.",
                    ),
                ))
            })
            .children(list_items);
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
                        |el| el.child(self.preference_warning(sky, window, cx)),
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

    pub(super) fn setting_row(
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
        let searching = pane.searching(cx);
        let inline_row = !searching
            && matches!(
                row,
                Row::Language | Row::Refresh | Row::Size | Row::Scale | Row::Density
            );
        let highlighted = pane.jump == Some(row) && pane.highlight.is_some();
        let (id, icon) = row.identity();
        let title = row.title(p);
        let description = row.description(p);
        if inline_row {
            let stack_inline = stack || row == Row::Scale;
            let summary = row.summary(
                p,
                self.auto_refresh_ms,
                &self.reading,
                self.selected_schedule(),
            );
            let picker = if row == Row::Size {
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
                            .clamp(i16::from(min), i16::from(max))
                            as u8;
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
            return setting_card(chrome, highlighted).child(
                div()
                    .id(id)
                    .accessibility_id(id)
                    .role(Role::Group)
                    .aria_label(match row.shortcut() {
                        Some((key, _)) => format!("{title} · {key} · {summary}"),
                        None => format!("{title} · {summary}"),
                    })
                    .track_focus(&pane.rows[row as usize])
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
                    .focus(move |s| sky.focus_outline(s))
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
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(title),
                                            )
                                            .when_some(row.shortcut(), |el, (key, _)| {
                                                el.child(key)
                                            }),
                                    )
                                    .child(div().text_color(rgb(sky.secondary)).child(description)),
                            ),
                    )
                    .child(picker),
            );
        }
        let expanded = !searching && pane.expanded == Some(row);
        let choices = if !expanded || matches!(row, Row::Family | Row::NumberFont) {
            Vec::new()
        } else {
            row.choices(p)
        };
        let summary = if row == Row::Schedule && self.schedule_conflict {
            p.tr("已暂停", "Paused").to_owned()
        } else if row == Row::NumberFont && self.reading.number_font.is_none() {
            format!("{} · {}", p.tr("自动", "Auto"), self.numbers)
        } else {
            row.summary(
                p,
                self.auto_refresh_ms,
                &self.reading,
                self.selected_schedule(),
            )
        };
        let value = if searching {
            row.category().label(p).to_owned()
        } else {
            summary.clone()
        };
        let below = stack
            || matches!(
                row,
                Row::Family | Row::NumberFont | Row::Sources | Row::Ssh | Row::Sync | Row::Quota
            );
        let is_inline_target = matches!(
            row,
            Row::Language
                | Row::Refresh
                | Row::Theme
                | Row::Material
                | Row::Size
                | Row::Scale
                | Row::Density
        );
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
            .when(!is_inline_target, |el| el.aria_expanded(expanded))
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
            .on_click(cx.listener(move |view, _, window, cx| view.reveal_setting(row, window, cx)))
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
                    .when(below, |el| el.child(div().child(text!(value.clone()))))
                    .when(row == Row::Family && (searching || !expanded), |el| {
                        el.when_some(self.fallback_notice(), |el, message| {
                            el.child(text!(message))
                        })
                    })
                    .when(row == Row::NumberFont && (searching || !expanded), |el| {
                        el.when_some(self.number_fallback_notice(), |el, message| {
                            el.child(text!(message))
                        })
                    })
                    .when(row == Row::Material, |el| {
                        el.child(text!(super::appearance::material_status_summary(p, actual)))
                    }),
            )
            .when_some(row.shortcut(), |el, (_, keys)| el.aria_keyshortcuts(keys))
            .when(!below, |el| el.child(text!(value)))
            .child(
                if is_inline_target {
                    Icon::Next
                } else if expanded {
                    Icon::Up
                } else {
                    Icon::Down
                }
                .sized(sky.metrics.px(18.)),
            );
        setting_card(chrome, highlighted)
            .child(header)
            .when(expanded, |el| {
                if row == Row::Family {
                    return el.child(
                        div()
                            .px(px(12.))
                            .pb(px(12.))
                            .when(!stack, |el| el.pl(sky.metrics.target()))
                            .child(self.font_picker_panel(pane, sky, cx)),
                    );
                }
                if row == Row::NumberFont {
                    return el.child(
                        div()
                            .px(px(12.))
                            .pb(px(12.))
                            .when(!stack, |el| el.pl(sky.metrics.target()))
                            .child(self.number_font_picker_panel(pane, sky, cx)),
                    );
                }
                if row == Row::Ssh {
                    return el.child(self.ssh_list(pane, sky, stack, cx));
                }
                if row == Row::Sync {
                    return el.child(self.sync_form(pane, sky, cx));
                }
                if row == Row::Quota {
                    return el.child(self.quota_settings(pane, sky, cx));
                }
                if row == Row::Sources {
                    return el.child(self.source_list(pane, sky, stack, cx));
                }
                if row == Row::Schedule && (p.damaged || self.schedule_conflict) {
                    return el.child(self.schedule_status());
                }
                let handles = (0..choices.len())
                    .map(|i| {
                        pane.actions
                            .focus((id, i), row.order() + i as isize + 1, cx)
                    })
                    .collect::<Vec<_>>();
                let focused = handles
                    .iter()
                    .position(|handle| self.reveal.targets(handle));
                let choices = choices.into_iter().zip(handles).enumerate();
                let options = div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(sky.metrics.gap(8.))
                    .py(px(8.))
                    .border_t_1()
                    .border_color(rgb(sky.divider))
                    .children(choices.map(|(i, (choice, focus))| {
                        let selected = choice == summary;
                        let name = format!("{id}-{i}");
                        div()
                            .id((id, i))
                            .accessibility_id(name)
                            .role(Role::RadioButton)
                            .aria_label(choice.clone())
                            .aria_toggled(if selected {
                                Toggled::True
                            } else {
                                Toggled::False
                            })
                            .track_focus(&focus)
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_shrink_0()
                            .max_w_full()
                            .min_h(sky.metrics.target())
                            .min_w(sky.metrics.target().max(px(64.)))
                            .when(row == Row::Schedule, |el| {
                                el.min_h(sky.metrics.target().max(px(45.)))
                                    .whitespace_nowrap()
                            })
                            .px(px(12.))
                            .rounded(px(6.))
                            .border_2()
                            .border_color(gpui::transparent_black())
                            .when(selected, |el| {
                                el.bg(rgb(sky.input_wash))
                                    .text_color(rgb(sky.input))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(Icon::Done.sized(sky.metrics.px(18.)))
                                    .gap(px(4.))
                            })
                            .hover(move |s| s.bg(rgb(sky.input_wash)).text_color(rgb(sky.input)))
                            .active(move |s| s.border_color(rgb(sky.focus)))
                            .focus(move |s| sky.focus_outline(s))
                            .child(choice.clone())
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if row == Row::Schedule {
                                    window.focus(&focus, cx);
                                }
                                view.choose(row, i, &choice, window, cx)
                            }))
                    }));
                el.child(
                    div()
                        .px(px(12.))
                        .pb(px(8.))
                        .when(!stack, |el| el.pl(sky.metrics.target()))
                        .child(Reveal::child(
                            options,
                            focused,
                            &pane.scroll[row.category() as usize],
                        ))
                        .when(row == Row::Schedule, |el| {
                            el.child(self.schedule_permissions(pane, sky, cx))
                        }),
                )
            })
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
