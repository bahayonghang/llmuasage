use gpui::{AnyElement, Context, Div, FontWeight, Role, Window, div, prelude::*, px, rgb, text};

use super::{
    Workbench,
    catalog::{AppearanceSection, DetailSlot, MaterialCard, Row},
    controls::{
        FocusScroll, SegmentedSpec, SliderSpec, SwitchSpec, reset_height, section_header,
        section_header_height, segmented_control, setting_card, slider_control, toggle_switch,
    },
};
use crate::{
    platform::{Appearance, EffectiveMaterial, MaterialReason, SolidBacking},
    prefs::{Backdrop, DEFAULT_SURFACE_WASH, Edit, Preferences},
    theme::{Chrome, Sky},
    workbench::icon::Icon,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ThemeChoice {
    System,
    Light,
    Dark,
    Oled,
}

impl ThemeChoice {
    pub const ALL: [Self; 4] = [Self::System, Self::Light, Self::Dark, Self::Oled];
}

pub(super) fn theme_index(p: Preferences) -> usize {
    if p.oled {
        3
    } else if p.follow_system {
        0
    } else if p.light {
        1
    } else {
        2
    }
}

pub(super) fn apply_theme_choice(prefs: &mut Preferences, choice: ThemeChoice, window_light: bool) {
    match choice {
        ThemeChoice::System => {
            prefs.oled = false;
            prefs.follow_system = true;
            prefs.system_changed(window_light);
        }
        ThemeChoice::Light => {
            prefs.oled = false;
            prefs.follow_system = false;
            prefs.light = true;
        }
        ThemeChoice::Dark => {
            prefs.oled = false;
            prefs.follow_system = false;
            prefs.light = false;
        }
        ThemeChoice::Oled => {
            prefs.oled = true;
            prefs.follow_system = false;
            prefs.light = false;
        }
    }
}

pub(super) fn apply_appearance_defaults(prefs: &mut Preferences) -> Vec<Edit> {
    prefs.light = false;
    prefs.follow_system = false;
    prefs.oled = false;
    prefs.backdrop = Backdrop::Mica;
    prefs.surface_wash = DEFAULT_SURFACE_WASH;
    prefs.reduce_transparency = false;
    prefs.solid_cleartype = false;
    Preferences::appearance_default_edits()
}

pub(super) fn backdrop_options(win11_supported: bool) -> &'static [Backdrop] {
    if win11_supported {
        &Backdrop::ALL
    } else {
        &[Backdrop::Solid]
    }
}

pub(super) fn backdrop_selected_index(options: &[Backdrop], preferred: Backdrop) -> usize {
    options.iter().position(|&b| b == preferred).unwrap_or(0)
}

pub(super) fn backdrop_label(backdrop: Backdrop, p: Preferences) -> &'static str {
    match backdrop {
        Backdrop::Mica => "Mica",
        Backdrop::MicaAlt => "Mica Alt",
        Backdrop::Acrylic => "Acrylic",
        Backdrop::Solid => p.tr("实色", "Solid"),
    }
}

pub(super) fn surface_wash_enabled(appearance: Appearance) -> bool {
    appearance.is_translucent()
}

pub(super) fn surface_wash_disabled_reason(
    p: Preferences,
    appearance: Appearance,
) -> Option<&'static str> {
    (!surface_wash_enabled(appearance)).then(|| material_reason_text(p, appearance.reason))
}

pub(super) fn solid_cleartype_visible(win11_supported: bool, preferred: Backdrop) -> bool {
    win11_supported && preferred == Backdrop::Solid
}

pub(super) fn effective_material_text(
    p: Preferences,
    effective: EffectiveMaterial,
    backing: SolidBacking,
) -> &'static str {
    match (effective, backing) {
        (EffectiveMaterial::Mica, _) => "Mica",
        (EffectiveMaterial::MicaAlt, _) => "Mica Alt",
        (EffectiveMaterial::Acrylic, _) => "Acrylic",
        (EffectiveMaterial::Solid, SolidBacking::InstantMica) => {
            p.tr("实色（瞬切 Mica 承托）", "Solid (Instant Mica backing)")
        }
        (EffectiveMaterial::Solid, SolidBacking::Opaque) => p.tr(
            "实色（全不透明 ClearType 承托）",
            "Solid (Opaque ClearType backing)",
        ),
    }
}

pub(super) fn material_reason_text(p: Preferences, reason: MaterialReason) -> &'static str {
    match reason {
        MaterialReason::Active => p.tr("原生材质已生效", "Native material is active"),
        MaterialReason::HighContrast => {
            p.tr("已开启 Windows 高对比度", "Windows High Contrast is on")
        }
        MaterialReason::HighContrastUnknown => p.tr(
            "无法确认高对比度状态（已回退实色）",
            "High contrast status unavailable (fallback to Solid)",
        ),
        MaterialReason::PreferencesDamaged => p.tr(
            "偏好文件损坏只读（已回退实色）",
            "Preferences file is damaged and read-only (fallback to Solid)",
        ),
        MaterialReason::SystemTransparencyOff => p.tr(
            "Windows 透明效果已关闭",
            "Windows transparency effects are off",
        ),
        MaterialReason::SystemTransparencyUnknown => p.tr(
            "无法确认系统透明效果状态（已回退实色）",
            "System transparency status unavailable (fallback to Solid)",
        ),
        MaterialReason::ReduceTransparency => p.tr(
            "已在应用内开启降低透明度",
            "Reduce transparency is enabled in app",
        ),
        MaterialReason::OledPureBlack => p.tr(
            "OLED 纯黑模式强制使用纯黑实色",
            "OLED Pure Black forces solid black",
        ),
        MaterialReason::UnsupportedOs => p.tr(
            "此系统不支持原生毛玻璃（需 Windows 11 22H2+）",
            "This system does not support native glass (requires Windows 11 22H2+)",
        ),
        MaterialReason::UserSelectedSolid => p.tr("用户主动选择实色", "Solid selected by user"),
        MaterialReason::DwmFailed => p.tr(
            "Windows DWM 未能应用窗口材质",
            "Windows DWM failed to apply window backdrop",
        ),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MaterialDiagnostics {
    pub preferred_label: &'static str,
    pub preferred_value: String,
    pub effective_label: &'static str,
    pub effective_value: &'static str,
    pub reason_label: &'static str,
    pub reason_value: &'static str,
}

pub(super) fn material_diagnostics(p: Preferences, actual: Appearance) -> MaterialDiagnostics {
    let base = backdrop_label(actual.preferred, p);
    let wash = p.surface_wash;
    let preferred_value = if p.oled {
        if p.english {
            format!("{base} (Wash {wash}%, OLED Pure Black)")
        } else {
            format!("{base}（柔雾 {wash}%，OLED 纯黑）")
        }
    } else if p.english {
        format!("{base} (Wash {wash}%)")
    } else {
        format!("{base}（柔雾 {wash}%）")
    };
    MaterialDiagnostics {
        preferred_label: p.tr("当前偏好", "Preferred"),
        preferred_value,
        effective_label: p.tr("实际生效材质", "Effective"),
        effective_value: effective_material_text(p, actual.effective, actual.backing),
        reason_label: p.tr("覆盖或降级原因", "Reason"),
        reason_value: material_reason_text(p, actual.reason),
    }
}

pub(super) fn material_status_summary(p: Preferences, actual: Appearance) -> String {
    format!(
        "{} · {}",
        effective_material_text(p, actual.effective, actual.backing),
        material_reason_text(p, actual.reason)
    )
}

fn row_heading(
    icon: Icon,
    title: &'static str,
    shortcut: Option<&'static str>,
    description: &'static str,
    note: Option<String>,
    stack: bool,
    sky: Sky,
) -> Div {
    div()
        .flex_1()
        .min_w_0()
        // 堆叠时主轴是竖直的，宽度要另行限定，长说明才会换行。
        .when(stack, |el| el.w_full().flex_none())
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
                        .when_some(shortcut, |el, key| el.child(key)),
                )
                .child(div().text_color(rgb(sky.secondary)).child(description))
                .when_some(note, |el, message| {
                    el.child(div().text_color(rgb(sky.secondary)).child(text!(message)))
                }),
        )
}

fn diagnostic_line(
    id: &'static str,
    label: &'static str,
    value: impl Into<gpui::SharedString>,
    stack: bool,
    sky: Sky,
) -> gpui::Stateful<Div> {
    let value = value.into();
    div()
        .id(id)
        .accessibility_id(id)
        .role(Role::Group)
        .aria_label(format!("{label}: {value}"))
        .flex()
        .when(stack, |el| el.flex_col().items_start().gap(px(2.)))
        .when(!stack, |el| el.items_baseline().gap(px(12.)))
        .child(
            div()
                .when(!stack, |el| el.w(px(136.)).flex_shrink_0())
                .text_color(rgb(sky.secondary))
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(value))
}

impl Workbench {
    pub(super) fn select_theme(
        &mut self,
        choice: ThemeChoice,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let window_light = matches!(
            window.appearance(),
            gpui::WindowAppearance::Light | gpui::WindowAppearance::VibrantLight
        );
        apply_theme_choice(&mut self.prefs, choice, window_light);
        self.save_theme(cx);
    }

    pub(super) fn select_backdrop(&mut self, backdrop: Backdrop, cx: &mut Context<Self>) {
        self.prefs.backdrop = backdrop;
        self.save_preferences(vec![Edit::Backdrop(backdrop)]);
        cx.notify();
    }

    fn set_surface_wash(&mut self, value: u8, cx: &mut Context<Self>) {
        let value = value.min(100);
        if self.prefs.surface_wash == value {
            return;
        }
        self.prefs.surface_wash = value;
        self.save_preferences(vec![Edit::SurfaceWash(value)]);
        cx.notify();
    }

    fn set_reduce_transparency(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.prefs.reduce_transparency = checked;
        self.save_preferences(vec![Edit::ReduceTransparency(checked)]);
        cx.notify();
    }

    fn set_solid_cleartype(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.prefs.solid_cleartype = checked;
        self.save_preferences(vec![Edit::SolidClearType(checked)]);
        cx.notify();
    }

    pub(super) fn reset_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let edits = apply_appearance_defaults(&mut self.prefs);
        if let Some(pane) = &mut self.settings {
            window.focus(&pane.reset_appearance, cx);
        }
        self.save_preferences(edits);
        cx.notify();
    }

    fn theme_card(&self, chrome: Chrome, stack: bool, cx: &Context<Self>) -> Div {
        let p = self.prefs;
        let sky = chrome.sky;
        let pane = self.settings.as_ref().unwrap();
        let row = Row::Theme;
        let (id, icon) = row.identity();
        let title = row.title(p);
        let description = row.description(p);
        let highlighted = pane.jump == Some(row) && pane.highlight.is_some();
        let choices = row.choices(p);
        let selected = theme_index(p);
        let summary = &choices[selected];
        let picker = segmented_control(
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
            |view, index, window, cx| {
                if let Some(&choice) = ThemeChoice::ALL.get(index) {
                    view.select_theme(choice, window, cx);
                }
            },
        );
        setting_card(chrome, highlighted).child(
            div()
                .id(id)
                .accessibility_id(id)
                .role(Role::Group)
                .aria_label(format!("{title} · Ctrl+T · {summary}"))
                .aria_keyshortcuts("Control+T")
                .track_focus(&pane.rows[row as usize])
                .flex()
                .when(stack, |el| el.flex_col().items_start())
                .when(!stack, |el| el.items_center())
                .gap(sky.metrics.gap(8.))
                .p(sky.metrics.gap(12.))
                .min_h(sky.metrics.px(64.).max(px(64.)))
                .rounded(px(8.))
                .border_2()
                .border_color(gpui::transparent_black())
                .focus(move |s| sky.focus_outline(s))
                .child(row_heading(
                    icon,
                    title,
                    Some("Ctrl+T"),
                    description,
                    None,
                    stack,
                    sky,
                ))
                .child(picker),
        )
    }

    fn material_card(
        &self,
        chrome: Chrome,
        appearance: Appearance,
        stack: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.prefs;
        let sky = chrome.sky;
        let pane = self.settings.as_ref().unwrap();
        let row = Row::Material;
        let (id, icon) = row.identity();
        let title = row.title(p);
        let description = row.description(p);
        let highlighted = pane.jump == Some(row) && pane.highlight.is_some();
        let win11 = appearance.win11_supported;
        let options = backdrop_options(win11);
        let labels: Vec<String> = options
            .iter()
            .map(|&b| backdrop_label(b, p).to_owned())
            .collect();
        let selected = backdrop_selected_index(options, p.backdrop);
        let summary = &labels[selected];
        let os_note = (!win11).then(|| {
            p.tr(
                "此系统不支持原生 Mica / Mica Alt / Acrylic，已固定为实色。",
                "This system does not support native Mica / Mica Alt / Acrylic. Solid is fixed.",
            )
            .to_owned()
        });
        let picker = segmented_control(
            SegmentedSpec {
                id,
                labels: &labels,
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
            move |view, index, _, cx| {
                if let Some(&backdrop) = backdrop_options(win11).get(index) {
                    view.select_backdrop(backdrop, cx);
                }
            },
        );
        setting_card(chrome, highlighted).child(
            div()
                .id(id)
                .accessibility_id(id)
                .role(Role::Group)
                .aria_label(format!("{title} · {summary}"))
                .track_focus(&pane.rows[row as usize])
                .flex()
                .when(stack, |el| el.flex_col().items_start())
                .when(!stack, |el| el.items_center())
                .gap(sky.metrics.gap(8.))
                .p(sky.metrics.gap(12.))
                .min_h(sky.metrics.px(64.).max(px(64.)))
                .rounded(px(8.))
                .border_2()
                .border_color(gpui::transparent_black())
                .focus(move |s| sky.focus_outline(s))
                .child(row_heading(
                    icon,
                    title,
                    None,
                    description,
                    os_note,
                    stack,
                    sky,
                ))
                .child(picker),
        )
    }

    fn surface_wash_card(
        &self,
        chrome: Chrome,
        appearance: Appearance,
        stack: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.prefs;
        let sky = chrome.sky;
        let pane = self.settings.as_ref().unwrap();
        let enabled = surface_wash_enabled(appearance);
        let title = p.tr("柔雾浓度", "Surface wash");
        let description = p.tr(
            "调节主壳层柔雾浓度（0–100%）。仅在原生毛玻璃生效时可调。",
            "Adjust shell surface wash (0–100%). Active only when a native glass material is effective.",
        );
        let note = surface_wash_disabled_reason(p, appearance)
            .map(|reason| format!("{} {reason}", p.tr("当前已禁用：", "Disabled:")));
        let focus = pane.material_stop(MaterialCard::SurfaceWash, cx);
        let slider = slider_control(
            SliderSpec {
                id: MaterialCard::SurfaceWash.control(),
                label: title,
                value: p.surface_wash,
                min: 0,
                max: 100,
                enabled,
            },
            &focus,
            sky,
            cx,
            |view, value, _, cx| view.set_surface_wash(value, cx),
        );
        setting_card(chrome, false).child(
            div()
                .id("surface-wash")
                .accessibility_id("surface-wash")
                .role(Role::Group)
                .aria_label(format!("{title} · {}%", p.surface_wash))
                .flex()
                .when(stack, |el| el.flex_col().items_start())
                .when(!stack, |el| el.items_center())
                .gap(sky.metrics.gap(8.))
                .p(sky.metrics.gap(12.))
                .min_h(sky.metrics.px(64.).max(px(64.)))
                .rounded(px(8.))
                .border_2()
                .border_color(gpui::transparent_black())
                .child(row_heading(
                    Icon::Material,
                    title,
                    None,
                    description,
                    note,
                    stack,
                    sky,
                ))
                .child(slider),
        )
    }

    fn reduce_transparency_card(&self, chrome: Chrome, stack: bool, cx: &Context<Self>) -> Div {
        let p = self.prefs;
        let sky = chrome.sky;
        let pane = self.settings.as_ref().unwrap();
        let title = p.tr("降低透明度", "Reduce transparency");
        let description = p.tr(
            "开启后立即强制全窗口使用实色；关闭后若无系统限制则恢复原材质偏好。",
            "Forces solid material across the window immediately; turning it off restores your backdrop preference when no system restriction applies.",
        );
        let state_label = if p.reduce_transparency {
            p.tr("开", "On")
        } else {
            p.tr("关", "Off")
        };
        let focus = pane.material_stop(MaterialCard::ReduceTransparency, cx);
        let switch = toggle_switch(
            SwitchSpec {
                id: MaterialCard::ReduceTransparency.control(),
                label: title,
                checked: p.reduce_transparency,
                enabled: true,
            },
            &focus,
            sky,
            cx,
            |view, checked, _, cx| view.set_reduce_transparency(checked, cx),
        );
        setting_card(chrome, false).child(
            div()
                .id("reduce-transparency")
                .accessibility_id("reduce-transparency")
                .role(Role::Group)
                .aria_label(format!("{title} · {state_label}"))
                .flex()
                .when(stack, |el| el.flex_col().items_start())
                .when(!stack, |el| el.items_center())
                .gap(sky.metrics.gap(8.))
                .p(sky.metrics.gap(12.))
                .min_h(sky.metrics.px(64.).max(px(64.)))
                .rounded(px(8.))
                .border_2()
                .border_color(gpui::transparent_black())
                .child(row_heading(
                    Icon::Material,
                    title,
                    None,
                    description,
                    None,
                    stack,
                    sky,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .flex_shrink_0()
                        .child(div().text_color(rgb(sky.secondary)).child(state_label))
                        .child(switch),
                ),
        )
    }

    fn solid_cleartype_card(&self, chrome: Chrome, stack: bool, cx: &Context<Self>) -> Div {
        let p = self.prefs;
        let sky = chrome.sky;
        let pane = self.settings.as_ref().unwrap();
        let title = p.tr("实色 ClearType 承托", "Solid ClearType backing");
        let description = p.tr(
            "改用全不透明表面以启用 ClearType 亚像素文字渲染；关闭时保留瞬切 Mica 承托。",
            "Use a fully opaque surface for ClearType subpixel text rendering; turning it off keeps instant Mica backing.",
        );
        let state_label = if p.solid_cleartype {
            p.tr("开", "On")
        } else {
            p.tr("关", "Off")
        };
        let focus = pane.material_stop(MaterialCard::SolidClearType, cx);
        let switch = toggle_switch(
            SwitchSpec {
                id: MaterialCard::SolidClearType.control(),
                label: title,
                checked: p.solid_cleartype,
                enabled: true,
            },
            &focus,
            sky,
            cx,
            |view, checked, _, cx| view.set_solid_cleartype(checked, cx),
        );
        setting_card(chrome, false).child(
            div()
                .id("solid-cleartype")
                .accessibility_id("solid-cleartype")
                .role(Role::Group)
                .aria_label(format!("{title} · {state_label}"))
                .flex()
                .when(stack, |el| el.flex_col().items_start())
                .when(!stack, |el| el.items_center())
                .gap(sky.metrics.gap(8.))
                .p(sky.metrics.gap(12.))
                .min_h(sky.metrics.px(64.).max(px(64.)))
                .rounded(px(8.))
                .border_2()
                .border_color(gpui::transparent_black())
                .child(row_heading(
                    Icon::Material,
                    title,
                    None,
                    description,
                    None,
                    stack,
                    sky,
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .flex_shrink_0()
                        .child(div().text_color(rgb(sky.secondary)).child(state_label))
                        .child(switch),
                ),
        )
    }

    fn material_diagnostics_card(
        &self,
        chrome: Chrome,
        appearance: Appearance,
        stack: bool,
    ) -> Div {
        let p = self.prefs;
        let sky = chrome.sky;
        let diag = material_diagnostics(p, appearance);
        let title = p.tr("材质诊断状态", "Material diagnostics");
        setting_card(chrome, false).child(
            div()
                .id("material-diagnostics")
                .accessibility_id("material-diagnostics")
                .role(Role::Group)
                .aria_label(title)
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(sky.metrics.gap(12.))
                .rounded(px(8.))
                .border_2()
                .border_color(gpui::transparent_black())
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(diagnostic_line(
                    "material-diagnostics-preferred",
                    diag.preferred_label,
                    diag.preferred_value,
                    stack,
                    sky,
                ))
                .child(diagnostic_line(
                    "material-diagnostics-effective",
                    diag.effective_label,
                    diag.effective_value,
                    stack,
                    sky,
                ))
                .child(diagnostic_line(
                    "material-diagnostics-reason",
                    diag.reason_label,
                    diag.reason_value,
                    stack,
                    sky,
                )),
        )
    }

    pub(super) fn appearance_entries(
        &self,
        chrome: Chrome,
        appearance: Appearance,
        columns: bool,
        stack: bool,
        cx: &Context<Self>,
    ) -> Vec<(DetailSlot, AnyElement)> {
        let p = self.prefs;
        let sky = chrome.sky;
        let pane = self.settings.as_ref().unwrap();
        let reset = chrome
            .button(
                "appearance-reset",
                p.tr("重置毛玻璃与外观", "Reset appearance"),
                Icon::Refresh,
                false,
            )
            .accessibility_id("appearance-reset")
            .h(reset_height(sky))
            .track_focus(&pane.reset_appearance)
            .on_click(cx.listener(|view, _, window, cx| view.reset_appearance(window, cx)))
            .into_any_element();
        let mut entries = vec![
            (
                DetailSlot::Section(AppearanceSection::Theme),
                section_header(
                    AppearanceSection::Theme.identity(),
                    AppearanceSection::Theme.title(p),
                    None,
                    sky,
                )
                // 右列的标题带重置按钮。两列等高，标题和第一张卡片才会对齐。
                .when(columns, |el| el.min_h(section_header_height(sky)))
                .into_any_element(),
            ),
            (
                DetailSlot::Row(Row::Theme),
                self.theme_card(chrome, stack, cx).into_any_element(),
            ),
            (
                DetailSlot::Section(AppearanceSection::Material),
                section_header(
                    AppearanceSection::Material.identity(),
                    AppearanceSection::Material.title(p),
                    Some(reset),
                    sky,
                )
                .into_any_element(),
            ),
            (
                DetailSlot::Row(Row::Material),
                self.material_card(chrome, appearance, stack, cx)
                    .into_any_element(),
            ),
            (
                DetailSlot::Material(MaterialCard::SurfaceWash),
                self.surface_wash_card(chrome, appearance, stack, cx)
                    .into_any_element(),
            ),
            (
                DetailSlot::Material(MaterialCard::ReduceTransparency),
                self.reduce_transparency_card(chrome, stack, cx)
                    .into_any_element(),
            ),
        ];
        if solid_cleartype_visible(appearance.win11_supported, p.backdrop) {
            entries.push((
                DetailSlot::Material(MaterialCard::SolidClearType),
                self.solid_cleartype_card(chrome, stack, cx)
                    .into_any_element(),
            ));
        }
        entries.push((
            DetailSlot::Auxiliary("material-diagnostics"),
            self.material_diagnostics_card(chrome, appearance, stack)
                .into_any_element(),
        ));
        entries
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::prefs::Reading;

    const ALL_REASONS: [MaterialReason; 11] = [
        MaterialReason::Active,
        MaterialReason::HighContrast,
        MaterialReason::HighContrastUnknown,
        MaterialReason::PreferencesDamaged,
        MaterialReason::SystemTransparencyOff,
        MaterialReason::SystemTransparencyUnknown,
        MaterialReason::ReduceTransparency,
        MaterialReason::OledPureBlack,
        MaterialReason::UnsupportedOs,
        MaterialReason::UserSelectedSolid,
        MaterialReason::DwmFailed,
    ];

    fn make_appearance(
        preferred: Backdrop,
        effective: EffectiveMaterial,
        backing: SolidBacking,
        reason: MaterialReason,
        win11_supported: bool,
    ) -> Appearance {
        Appearance {
            preferred,
            effective,
            backing,
            reason,
            win11_supported,
            contrast: None,
        }
    }

    #[test]
    fn backdrop_options_stratify_by_win11_support() {
        assert_eq!(backdrop_options(true), &Backdrop::ALL);
        assert_eq!(backdrop_options(false), &[Backdrop::Solid]);

        assert_eq!(
            backdrop_selected_index(backdrop_options(true), Backdrop::Mica),
            0
        );
        assert_eq!(
            backdrop_selected_index(backdrop_options(true), Backdrop::MicaAlt),
            1
        );
        assert_eq!(
            backdrop_selected_index(backdrop_options(true), Backdrop::Acrylic),
            2
        );
        assert_eq!(
            backdrop_selected_index(backdrop_options(true), Backdrop::Solid),
            3
        );

        // Unsupported OS hides non-Solid backdrops and falls back cleanly to Solid index 0.
        for preferred in Backdrop::ALL {
            assert_eq!(
                backdrop_selected_index(backdrop_options(false), preferred),
                0
            );
        }
    }

    #[test]
    fn solid_cleartype_is_visible_only_on_win11_with_solid_backdrop() {
        for backdrop in Backdrop::ALL {
            assert!(!solid_cleartype_visible(false, backdrop));
            assert_eq!(
                solid_cleartype_visible(true, backdrop),
                backdrop == Backdrop::Solid
            );
        }
    }

    #[test]
    fn surface_wash_is_enabled_only_when_effective_material_is_translucent() {
        let p = Preferences::default();
        for effective in [
            EffectiveMaterial::Mica,
            EffectiveMaterial::MicaAlt,
            EffectiveMaterial::Acrylic,
        ] {
            let actual = make_appearance(
                Backdrop::Mica,
                effective,
                SolidBacking::Opaque,
                MaterialReason::Active,
                true,
            );
            assert!(surface_wash_enabled(actual));
            assert_eq!(surface_wash_disabled_reason(p, actual), None);
        }

        for reason in ALL_REASONS {
            if reason == MaterialReason::Active {
                continue;
            }
            let actual = make_appearance(
                Backdrop::Acrylic,
                EffectiveMaterial::Solid,
                SolidBacking::Opaque,
                reason,
                reason != MaterialReason::UnsupportedOs,
            );
            assert!(!surface_wash_enabled(actual));
            assert_eq!(
                surface_wash_disabled_reason(p, actual),
                Some(material_reason_text(p, reason))
            );
        }
    }

    #[test]
    fn material_diagnostics_cover_all_eleven_reasons_and_distinguish_solid_backings() {
        for english in [false, true] {
            let p = Preferences {
                english,
                surface_wash: 37,
                oled: false,
                ..Preferences::default()
            };
            let mut seen_reasons = BTreeSet::new();
            for reason in ALL_REASONS {
                let effective = if reason == MaterialReason::Active {
                    EffectiveMaterial::MicaAlt
                } else {
                    EffectiveMaterial::Solid
                };
                let actual = make_appearance(
                    Backdrop::MicaAlt,
                    effective,
                    SolidBacking::Opaque,
                    reason,
                    true,
                );
                let diag = material_diagnostics(p, actual);
                assert!(!diag.preferred_label.is_empty());
                assert!(!diag.effective_label.is_empty());
                assert!(!diag.reason_label.is_empty());
                assert!(diag.preferred_value.contains("Mica Alt"));
                assert!(diag.preferred_value.contains("37%"));
                assert!(!diag.preferred_value.contains("OLED"));
                assert!(!diag.reason_value.is_empty());
                assert!(
                    seen_reasons.insert(diag.reason_value),
                    "duplicate reason text for {reason:?} (english={english})"
                );
            }
            assert_eq!(seen_reasons.len(), 11);

            let damaged = material_diagnostics(
                p,
                make_appearance(
                    Backdrop::Solid,
                    EffectiveMaterial::Solid,
                    SolidBacking::Opaque,
                    MaterialReason::PreferencesDamaged,
                    true,
                ),
            );
            let user_solid = material_diagnostics(
                p,
                make_appearance(
                    Backdrop::Solid,
                    EffectiveMaterial::Solid,
                    SolidBacking::InstantMica,
                    MaterialReason::UserSelectedSolid,
                    true,
                ),
            );
            assert_ne!(damaged.reason_value, user_solid.reason_value);
            assert_ne!(damaged.effective_value, user_solid.effective_value);

            let oled_pref = Preferences {
                oled: true,
                surface_wash: 60,
                ..p
            };
            let oled_diag = material_diagnostics(
                oled_pref,
                make_appearance(
                    Backdrop::Acrylic,
                    EffectiveMaterial::Solid,
                    SolidBacking::Opaque,
                    MaterialReason::OledPureBlack,
                    true,
                ),
            );
            assert!(oled_diag.preferred_value.contains("Acrylic"));
            assert!(oled_diag.preferred_value.contains("60%"));
            assert!(oled_diag.preferred_value.contains("OLED"));

            let summary_instant = material_status_summary(
                p,
                make_appearance(
                    Backdrop::Solid,
                    EffectiveMaterial::Solid,
                    SolidBacking::InstantMica,
                    MaterialReason::UserSelectedSolid,
                    true,
                ),
            );
            let summary_opaque = material_status_summary(
                p,
                make_appearance(
                    Backdrop::Solid,
                    EffectiveMaterial::Solid,
                    SolidBacking::Opaque,
                    MaterialReason::PreferencesDamaged,
                    true,
                ),
            );
            assert_ne!(summary_instant, summary_opaque);
            assert!(summary_instant.contains(user_solid.effective_value));
            assert!(summary_opaque.contains(damaged.reason_value));
        }
    }

    #[test]
    fn appearance_reset_restores_defaults_without_touching_reading_or_locale() {
        let mut prefs = Preferences {
            english: true,
            light: true,
            follow_system: false,
            oled: true,
            backdrop: Backdrop::Acrylic,
            surface_wash: 12,
            reduce_transparency: true,
            solid_cleartype: true,
            damaged: false,
        };
        let reading = Reading {
            family: "Cascadia Mono".into(),
            number_font: Some("Cascadia Code".into()),
            text_size: 17,
            ui_scale: 125,
            density: crate::prefs::Density::Compact,
        };
        let reading_before = reading.clone();
        let edits = apply_appearance_defaults(&mut prefs);

        assert!(prefs.english);
        assert!(!prefs.light);
        assert!(!prefs.follow_system);
        assert!(!prefs.oled);
        assert_eq!(prefs.backdrop, Backdrop::Mica);
        assert_eq!(prefs.surface_wash, DEFAULT_SURFACE_WASH);
        assert!(!prefs.reduce_transparency);
        assert!(!prefs.solid_cleartype);
        assert_eq!(reading, reading_before);
        assert!(!edits.iter().any(|edit| matches!(
            edit,
            Edit::FontFamily(_)
                | Edit::NumberFont(_)
                | Edit::TextSize(_)
                | Edit::UiScale(_)
                | Edit::Density(_)
                | Edit::Locale(_)
        )));
    }

    #[test]
    fn oled_preserves_backdrop_and_ctrl_t_switches_oled_to_light() {
        let mut prefs = Preferences {
            backdrop: Backdrop::Acrylic,
            ..Preferences::default()
        };
        apply_theme_choice(&mut prefs, ThemeChoice::Oled, true);
        assert!(prefs.oled);
        assert!(!prefs.follow_system);
        assert!(!prefs.light);
        assert_eq!(prefs.backdrop, Backdrop::Acrylic);
        assert_eq!(theme_index(prefs), 3);

        prefs.toggle_theme();
        assert!(!prefs.oled);
        assert!(!prefs.follow_system);
        assert!(prefs.light);
        assert_eq!(prefs.backdrop, Backdrop::Acrylic);
        assert_eq!(theme_index(prefs), 1);

        apply_theme_choice(&mut prefs, ThemeChoice::System, false);
        assert!(prefs.follow_system);
        assert!(!prefs.oled);
        assert!(!prefs.light);
        assert_eq!(theme_index(prefs), 0);

        apply_theme_choice(&mut prefs, ThemeChoice::Dark, true);
        assert!(!prefs.follow_system);
        assert!(!prefs.oled);
        assert!(!prefs.light);
        assert_eq!(theme_index(prefs), 2);
    }
}
