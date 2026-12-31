//! Only policy reads happen here. Visiting settings never starts a quota check.
use super::{Category, Pane, Preferences, Row, Sky, Workbench, live_status, sync::SettingsFailure};
use crate::workbench::{
    controls::{Reveal, Unavailable},
    filters::action,
};
use gpui::{Context, Div, Role, SharedString, Toggled, Window, div, prelude::*, px, rgb, text};
use llmusage::runtime::policy::{DEFAULT_QUOTA_TTL_SECONDS, PROVIDERS, PolicyChange, SharedPolicy};
use llmusage::subscription::PROVIDER_NAMES as NAMES;
use std::sync::Arc;

const TTL: [u32; 6] = [60, 300, 600, 1800, 3600, 86400];

fn duration(seconds: u32, p: Preferences) -> String {
    if seconds.is_multiple_of(3600) {
        format!("{} {}", seconds / 3600, p.tr("小时", "h"))
    } else if seconds.is_multiple_of(60) {
        format!("{} {}", seconds / 60, p.tr("分钟", "min"))
    } else {
        format!("{seconds} {}", p.tr("秒", "s"))
    }
}

pub(super) fn labels(p: Preferences) -> Vec<String> {
    NAMES
        .into_iter()
        .chain([
            p.tr("恢复默认", "Restore default"),
            p.tr("重新加载", "Reload"),
        ])
        .map(str::to_owned)
        .chain(TTL.map(|seconds| duration(seconds, p)))
        .collect()
}

fn pressed(sky: Sky, style: gpui::StyleRefinement) -> gpui::StyleRefinement {
    style
        .rounded(px(2.))
        .bg(rgb(sky.rail))
        .text_color(rgb(sky.ink))
}

#[derive(Default)]
pub(super) struct QuotaPane {
    policy: Option<Arc<SharedPolicy>>,
    pending: Option<Arc<()>>,
    saved: bool,
    failed: Option<SettingsFailure>,
}

impl Workbench {
    pub(super) fn request_quota_setting(
        &mut self,
        edit: Option<(PolicyChange, gpui::FocusHandle)>,
        cx: &mut Context<Self>,
    ) {
        let Some(pane) = self.settings.as_mut() else {
            return;
        };
        let state = &mut pane.quota;
        if state.pending.is_some() {
            return;
        }
        let (change, invoker) = edit.unzip();
        if let Some(PolicyChange::QuotaTtl(seconds)) = &change
            && state
                .policy
                .as_ref()
                .is_some_and(|p| p.quota_ttl_seconds() == *seconds)
        {
            return;
        }
        let token = Arc::new(());
        state.pending = Some(token.clone());
        let base = state.policy.clone();
        let saving = change.is_some();
        let paths = self.paths.clone();
        let io = cx.background_spawn(async move {
            match change {
                Some(change) => base.ok_or(SettingsFailure::Conflict)?.try_save(&[change]),
                None => SharedPolicy::try_load(&paths),
            }
            .map_err(|error| SettingsFailure::from_error(error, saving))
        });
        cx.spawn(async move |this, cx| {
            let result = io.await;
            let _ = this.update_in(cx, |view, window, cx| {
                let Some(pane) = &mut view.settings else {
                    return;
                };
                let state = &mut pane.quota;
                if !state
                    .pending
                    .as_ref()
                    .is_some_and(|t| Arc::ptr_eq(t, &token))
                {
                    return;
                }
                state.pending = None;
                state.saved = saving && result.is_ok();
                match result {
                    Ok(policy) => {
                        state.failed = None;
                        state.policy = Some(Arc::new(policy));
                    }
                    Err(error) => {
                        state.failed = Some(error);
                        state.policy = None;
                        // 保存失败会移除编辑控件。只接替仍在该控件上的焦点。
                        if pane.expanded == Some(Row::Quota)
                            && invoker.is_some_and(|focus| focus.is_focused(window))
                        {
                            let order = Row::Quota.order() + 1;
                            let reload = pane.actions.focus(Command::Reload.id(), order, cx);
                            window.focus(&reload, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn quota_settings(&self, pane: &Pane, sky: Sky, cx: &Context<Self>) -> Div {
        let p = self.prefs;
        let state = &pane.quota;
        let mut slot = 0;
        let mut focused = None;
        let mut button = |index: usize, label: String, command: Command| {
            slot += 1;
            let id = SharedString::from(command.id());
            let order = Row::Quota.order() + slot;
            let focus = pane.actions.focus(id.clone(), order, cx);
            if self.reveal.targets(&focus) {
                focused = Some(index);
            }
            let selected = command.selected(state.policy.as_deref());
            let mut control = action(id.clone(), label.clone(), order, selected, sky)
                .track_focus(&focus)
                .min_h(sky.metrics.target().max(px(45.)))
                .min_w(sky.metrics.target().max(px(45.)))
                .accessibility_id(id);
            if matches!(command, Command::Toggle(..) | Command::Duration(_)) {
                control = control
                    .role(if matches!(command, Command::Toggle(..)) {
                        Role::CheckBox
                    } else {
                        Role::RadioButton
                    })
                    .aria_toggled(if selected {
                        Toggled::True
                    } else {
                        Toggled::False
                    });
            }
            if state.pending.is_some() {
                return Unavailable(control.cursor_not_allowed(), true).into_any_element();
            }
            control
                .when(!sky.high_contrast, |el| el.active(move |s| pressed(sky, s)))
                .on_click(cx.listener(move |view, _, window: &mut Window, cx| {
                    window.focus(&focus, cx);
                    let edit = command
                        .change(selected)
                        .map(|change| (change, focus.clone()));
                    view.request_quota_setting(edit, cx);
                }))
                .into_any_element()
        };
        let notice = if state.pending.is_some() {
            p.tr("正在处理…", "Working…")
        } else if let Some(error) = state.failed {
            error.message(p)
        } else if state.saved {
            p.tr(
                "已保存。桌面和 TUI 共用此设置。",
                "Saved for both desktop and TUI.",
            )
        } else {
            p.tr(
                "更改自动保存。此处不读取凭据或联网。",
                "Changes save automatically. Settings never check sign-ins or contact providers.",
            )
        };
        let group = || {
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap(sky.metrics.gap(8.))
        };
        let mut list = div()
            .flex()
            .flex_col()
            .px(sky.metrics.gap(8.))
            .gap(sky.metrics.gap(12.))
            .child(
                group()
                    .child(button(
                        0,
                        p.tr("重新加载", "Reload").into(),
                        Command::Reload,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(live_status("quota-settings-state", notice)),
                    ),
            );
        let scroll = &pane.scroll[Category::Quota as usize];
        let Some(policy) = &state.policy else {
            return Reveal::child(list, focused, scroll);
        };
        let mut providers = group();
        for (i, name) in NAMES.into_iter().enumerate() {
            let status = if policy.quota_enabled(PROVIDERS[i]) {
                p.tr("已启用", "Enabled")
            } else {
                p.tr("已停用", "Disabled")
            };
            providers =
                providers.child(button(1, format!("{name} · {status}"), Command::Toggle(i)));
        }
        let ttl = duration(policy.quota_ttl_seconds(), p);
        list=list.child(providers)
            .child(div().mt(sky.metrics.gap(8.)).child(text!(format!("{} · {ttl}",p.tr("缓存有效期","Cache lifetime")))))
            .child(div().text_color(rgb(sky.secondary)).child(p.tr(
                "可选 1 分钟至 24 小时，默认 5 分钟。手动刷新会跳过缓存。",
                "Choose from 1 minute to 24 hours. The default is 5 minutes. Refresh skips the cache."
            )));
        let mut choices = group();
        for seconds in TTL {
            choices = choices.child(button(4, duration(seconds, p), Command::Duration(seconds)));
        }
        list = list.child(choices).child(group().child(button(
            5,
            p.tr("恢复默认", "Restore default").into(),
            Command::Reset,
        )));
        Reveal::child(list, focused, scroll)
    }
}

#[derive(Clone, Copy)]
enum Command {
    Reload,
    Toggle(usize),
    Duration(u32),
    Reset,
}

impl Command {
    fn id(self) -> String {
        match self {
            Self::Reload => "quota-reload".into(),
            Self::Toggle(i) => format!("quota-provider-{}", PROVIDERS[i]),
            Self::Duration(seconds) => format!("quota-ttl-{seconds}"),
            Self::Reset => "quota-reset".into(),
        }
    }
    fn selected(self, policy: Option<&SharedPolicy>) -> bool {
        policy.is_some_and(|p| match self {
            Self::Toggle(i) => p.quota_enabled(PROVIDERS[i]),
            Self::Duration(seconds) => p.quota_ttl_seconds() == seconds,
            _ => false,
        })
    }
    fn change(self, selected: bool) -> Option<PolicyChange> {
        match self {
            Self::Reload => None,
            Self::Toggle(i) => Some(PolicyChange::QuotaEnabled(PROVIDERS[i].into(), !selected)),
            Self::Duration(seconds) => Some(PolicyChange::QuotaTtl(seconds)),
            Self::Reset => Some(PolicyChange::QuotaTtl(DEFAULT_QUOTA_TTL_SECONDS)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Refineable, Style, StyleRefinement};

    #[test]
    fn quota_press_changes_the_hover_fill_and_preserves_keyboard_focus() {
        for light in [true, false] {
            let sky = Sky::new(light, false, None);
            let hover = StyleRefinement::default()
                .bg(rgb(sky.input_wash))
                .text_color(rgb(sky.input));
            let mut control = Style::default();
            control.refine(&sky.focus_outline(StyleRefinement::default()));
            control.refine(&hover);
            let before = control.background.clone();
            control.refine(&pressed(sky, StyleRefinement::default()));
            assert_ne!(control.background, before);
            assert_eq!(control.text.color, Some(rgb(sky.ink).into()));
            assert_eq!(control.border_color, Some(rgb(sky.focus).into()));
        }
    }
}
