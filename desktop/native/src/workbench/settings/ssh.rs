//! Local registration snapshot and explicit, cancellable SSH operations.
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{Category, Field, Pane, Preferences, Row, Sky, Workbench, live_status};
use crate::workbench::controls::{Reveal, Unavailable};
use gpui::{
    AppContext, Context, Div, Entity, FocusHandle, FontWeight, SharedString, Subscription, Window,
    div, prelude::*, px, rgb, text,
};
use llmusage::remote::{HostIssue, ManagedHosts, SshOperation, TestedHost};

const LABEL: &str = "ssh-label";
const TARGET: &str = "ssh-target";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Reload,
    Test,
    Save,
    Toggle(usize),
    Ask(usize),
    Remove(usize),
    Cancel,
}

fn unavailable(button: gpui::Stateful<Div>, active: Option<Action>) -> Unavailable {
    Unavailable(button, active.is_some())
}

fn toggle_label(p: Preferences, enabled: bool) -> &'static str {
    if enabled {
        p.tr("已启用", "Enabled")
    } else {
        p.tr("已停用", "Disabled")
    }
}

pub(super) fn action_labels(p: Preferences) -> Vec<&'static str> {
    vec![
        p.tr("测试连接", "Test connection"),
        p.tr("保存主机", "Save host"),
        p.tr("重新加载", "Reload"),
        p.tr("移除", "Remove"),
        p.tr("取消", "Cancel"),
        toggle_label(p, true),
        toggle_label(p, false),
    ]
}

#[derive(Clone, Copy)]
enum Notice {
    Initial,
    Tested(u32),
    Saved,
    Removed,
    Updated,
    SavedRefreshPending,
    Failed(HostIssue),
}

impl Notice {
    fn label(self, p: Preferences) -> String {
        use HostIssue::*;
        match self {
            Self::Initial => p.tr("测试仅检查版本与协议。保存会再次握手并启用主机。", "Testing checks version and protocol only. Saving checks again and enables the host."),
            Self::Tested(protocol) => return format!("{} {protocol}",p.tr("测试通过，尚未保存。分片协议", "Test passed. Not saved. Shard protocol")),
            Self::Saved => p.tr("已登记并启用。","Registered and enabled."),
            Self::Removed => p.tr("已移除，历史用量已保留。","Removed. Usage history kept."),
            Self::Updated => p.tr("已保存，下次同步生效。","Saved for the next sync."),
            Self::SavedRefreshPending => p.tr("已保存。请重新加载主机列表查看更改。","Saved. Reload the list to see your changes."),
            Self::Failed(Invalid) => p.tr("检查主机标识和目标。请勿使用来源名称或输入口令。","Check the label and target. Avoid source names and passwords."),
            Self::Failed(Duplicate) => p.tr("该标识已登记或由本机保留，请换用其他标识。","This label is registered or reserved for this computer. Choose another."),
            Self::Failed(History) => p.tr("该标识已有其他目标的历史，请使用新标识。","Usage history belongs to another destination. Use a new label."),
            Self::Failed(Protocol) => p.tr("分片协议不一致，请升级远端 llmusage 后重试。","Shard protocol mismatch. Update llmusage on the remote host and retry."),
            Self::Failed(Connection) => p.tr("连接失败。请检查 SSH 信任、认证与远端安装。","Connection failed. Check SSH trust, authentication and the remote installation."),
            Self::Failed(Timeout) => p.tr("连接超时，请检查网络后重试。","Connection timed out. Check the network and retry."),
            Self::Failed(Cancelled) => p.tr("已取消，未保存。","Cancelled. Not saved."),
            Self::Failed(Busy) => p.tr("同步或设置正在写入，请稍后重新加载并重试。","Sync or settings are busy. Reload and retry when ready."),
            Self::Failed(Changed) => p.tr("主机信息已变更或测试已过期。请重新加载并测试。","Registration changed or the test expired. Reload and test again."),
            Self::Failed(Storage) => p.tr("无法读写。请检查 sync-policy.json、主机登记和写入权限，然后重新加载。","Check sync-policy.json, registrations and write access, then reload."),
        }.into()
    }
}

struct TestedDraft {
    host: TestedHost,
    _expiry: gpui::Task<()>,
}

impl TestedDraft {
    fn new(host: TestedHost, completed: Instant, cx: &mut Context<Workbench>) -> Self {
        // 从握手完成起算，扣掉结果在 UI 队列中的等待时间。300 秒对应 TestedHost::matches。
        let remaining = Duration::from_secs(300).saturating_sub(completed.elapsed());
        let timer = cx.background_executor().timer(remaining);
        // 草稿失效时随之取消。到期只触发重绘，不用旧结果回写当前草稿。
        let expiry = cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |_, cx| cx.notify());
        });
        Self {
            host,
            _expiry: expiry,
        }
    }
}

pub(super) struct SshPane {
    label: Entity<Field>,
    target: Entity<Field>,
    _observe: [Subscription; 2],
    hosts: Option<Arc<ManagedHosts>>,
    tested: Option<TestedDraft>,
    notice: Notice,
    active: Option<(Action, Arc<SshOperation>)>,
    confirm: Option<usize>,
    invoker: Option<FocusHandle>,
}

impl Drop for SshPane {
    fn drop(&mut self) {
        self.dismiss();
    }
}

impl SshPane {
    pub(super) fn new(p: Preferences, cx: &mut Context<Workbench>) -> Self {
        let field = |id, order, cx: &mut Context<Workbench>| {
            cx.new(|cx| {
                Field::new(String::new(), "", "", Row::Ssh.order() + order, cx)
                    .named(id, id == TARGET)
            })
        };
        let label = field(LABEL, 1, cx);
        let target = field(TARGET, 2, cx);
        let observe = [&label, &target].map(|f| {
            let mut revision = f.read(cx).revision;
            cx.observe(f, move |view, field, cx| {
                let current = field.read(cx).revision;
                if current == revision {
                    return;
                }
                revision = current;
                if let Some(pane) = &mut view.settings {
                    if pane.ssh.probing() {
                        pane.ssh.dismiss();
                    }
                    pane.ssh.tested = None;
                    pane.ssh.notice = Notice::Initial;
                    cx.notify();
                }
            })
        });
        let pane = Self {
            label,
            target,
            _observe: observe,
            hosts: None,
            tested: None,
            notice: Notice::Initial,
            active: None,
            confirm: None,
            invoker: None,
        };
        pane.localize(p, cx);
        pane
    }

    pub(super) fn localize(&self, p: Preferences, cx: &mut Context<Workbench>) {
        self.label.update(cx, |f, _| {
            f.set_labels(
                p.tr("主机标识", "Host label"),
                p.tr("唯一标识，如 lab", "Unique label, e.g. lab"),
            )
        });
        self.target.update(cx, |f, _| {
            f.set_labels(
                p.tr("SSH 目标", "SSH target"),
                p.tr(
                    "SSH 别名或 user@host，请勿输入口令",
                    "SSH alias or user@host, no passwords",
                ),
            )
        });
    }

    fn probing(&self) -> bool {
        matches!(self.active, Some((Action::Test | Action::Save, _)))
    }

    pub(super) fn dismiss(&mut self) {
        if let Some((_, op)) = self.active.take() {
            op.cancel();
        }
        self.tested = None;
        self.confirm = None;
        self.invoker = None;
        self.notice = Notice::Initial;
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Workbench>) {
        if let Some((_, op)) = &self.active {
            if !op.cancel() {
                return;
            }
            self.active = None;
            self.tested = None;
            self.notice = Notice::Failed(HostIssue::Cancelled);
        }
        self.confirm = None;
        if let Some(handle) = self.invoker.take() {
            window.focus(&handle, cx);
        }
        cx.notify();
    }
}

impl Workbench {
    pub(super) fn load_ssh(&mut self, cx: &mut Context<Self>) {
        self.request_ssh(Action::Reload, cx);
    }

    pub(super) fn back_ssh(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(pane) = self.settings.as_mut() else {
            return false;
        };
        let state = &mut pane.ssh;
        if state.label.read(cx).composing() || state.target.read(cx).composing() {
            cx.propagate();
            return true;
        }
        if state.confirm.is_some() || state.probing() {
            state.cancel(window, cx);
            return true;
        }
        state.dismiss();
        false
    }

    fn request_ssh(&mut self, action: Action, cx: &mut Context<Self>) {
        let Some(pane) = self.settings.as_mut() else {
            return;
        };
        let state = &mut pane.ssh;
        if state.active.is_some() {
            return;
        }
        let label = state.label.read(cx).value.clone();
        let target = state.target.read(cx).value.clone();
        let snapshot = state.hosts.clone();
        let previous = state.tested.take().map(|draft| draft.host);
        let paths = self.paths.clone();
        let op = Arc::new(SshOperation::default());
        state.active = Some((action, op.clone()));
        state.confirm = None;
        let task = op.clone();
        let work = cx.background_spawn(async move {
            let load = || ManagedHosts::load(&paths).map(Arc::new);
            if action == Action::Reload {
                return load().map(|hosts| (Some(hosts), None, Notice::Initial));
            }
            let hosts = snapshot.ok_or(HostIssue::Storage)?;
            let entry = |i: usize| hosts.list().get(i).ok_or(HostIssue::Changed);
            let notice = match action {
                Action::Test => {
                    let checked = hosts.test(&label, &target, task.as_ref())?;
                    let completed = Instant::now();
                    let protocol = checked.protocol();
                    return Ok((
                        Some(hosts),
                        Some((checked, completed)),
                        Notice::Tested(protocol),
                    ));
                }
                Action::Save => {
                    hosts.register(&previous.ok_or(HostIssue::Changed)?, &label, &target, &task)?;
                    Notice::Saved
                }
                Action::Toggle(i) => {
                    let old = entry(i)?;
                    hosts.set_enabled(old, !hosts.enabled(old))?;
                    Notice::Updated
                }
                Action::Remove(i) => {
                    hosts.remove(entry(i)?)?;
                    Notice::Removed
                }
                _ => return Err(HostIssue::Changed),
            };
            // The mutation has committed. A failed read must not invite
            // another write or leave controls bound to the old snapshot.
            Ok(match load() {
                Ok(hosts) => (Some(hosts), None, notice),
                Err(_) => (None, None, Notice::SavedRefreshPending),
            })
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |view, cx| {
                let Some(pane) = view.settings.as_mut() else {
                    return;
                };
                let state = &mut pane.ssh;
                if !state
                    .active
                    .as_ref()
                    .is_some_and(|(_, current)| Arc::ptr_eq(current, &op))
                {
                    return;
                }
                state.active = None;
                state.invoker = None;
                match result {
                    Ok((hosts, tested, notice)) => {
                        if action == Action::Save {
                            *state = SshPane::new(view.prefs, cx);
                        }
                        state.hosts = hosts;
                        state.tested =
                            tested.map(|(host, completed)| TestedDraft::new(host, completed, cx));
                        state.notice = notice;
                    }
                    Err(issue) => {
                        if action == Action::Reload
                            || matches!(issue, HostIssue::Changed | HostIssue::Storage)
                        {
                            state.hosts = None;
                        }
                        state.notice = Notice::Failed(issue);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Workbench {
    pub(super) fn ssh_list(&self, pane: &Pane, sky: Sky, stack: bool, cx: &Context<Self>) -> Div {
        let p = self.prefs;
        let state = &pane.ssh;
        let labels = action_labels(p);
        let base = Row::Ssh.order();
        let mut focused = [&state.label, &state.target]
            .iter()
            .position(|field| self.reveal.targets(&field.read(cx).focus));
        let mut button = |row: usize,
                          order: isize,
                          id: String,
                          host: &str,
                          label: &str,
                          action: Action,
                          disabled: bool| {
            let key = SharedString::from(id);
            let handle = pane.actions.focus(key.clone(), base + order, cx);
            if self.reveal.targets(&handle) {
                focused = Some(row);
            }
            let name = if host.is_empty() {
                label.to_owned()
            } else {
                format!("{host} · {label}")
            };
            let selected = if let Action::Toggle(i) = action {
                state
                    .hosts
                    .as_ref()
                    .is_some_and(|h| h.enabled(&h.list()[i]))
            } else {
                false
            };
            let button = super::super::filters::action(
                key.clone(),
                label.to_owned(),
                base + order,
                selected,
                sky,
            )
            .min_w(sky.metrics.target().max(px(45.)))
            .min_h(sky.metrics.target().max(px(45.)))
            .track_focus(&handle)
            .accessibility_id(key)
            .aria_label(name)
            .when(matches!(action, Action::Toggle(_)), |el| {
                el.role(gpui::Role::CheckBox).aria_toggled(if selected {
                    gpui::Toggled::True
                } else {
                    gpui::Toggled::False
                })
            })
            .active(move |s| s.border_color(rgb(sky.focus)));
            if disabled || state.active.is_some() && action != Action::Cancel {
                return unavailable(
                    button.cursor_not_allowed().text_color(rgb(sky.secondary)),
                    state.active.as_ref().map(|(action, _)| *action),
                )
                .into_any_element();
            }
            button
                .on_click(cx.listener(move |view, _, window: &mut Window, cx| {
                    let Some(pane) = view.settings.as_mut() else {
                        return;
                    };
                    let state = &mut pane.ssh;
                    if action == Action::Cancel {
                        state.cancel(window, cx);
                        return;
                    }
                    if state.active.is_some() {
                        return;
                    }
                    window.focus(&handle, cx);
                    match action {
                        Action::Ask(i) => {
                            state.confirm = Some(i);
                            state.invoker = Some(handle.clone());
                            let cancel =
                                pane.actions
                                    .focus("ssh-keep", base + 10 + i as isize * 4, cx);
                            window.focus(&cancel, cx);
                            cx.notify();
                            return;
                        }
                        Action::Remove(_) => {
                            let reload = pane.actions.focus("ssh-reload", base + 6, cx);
                            window.focus(&reload, cx);
                        }
                        Action::Test | Action::Save => state.invoker = Some(handle.clone()),
                        _ => {}
                    }
                    view.request_ssh(action, cx);
                }))
                .into_any_element()
        };
        let ready = state.hosts.is_some();
        let label = state.label.read(cx);
        let target = state.target.read(cx);
        let incomplete = !ready
            || label.value.is_empty()
            || target.value.is_empty()
            || label.composing()
            || target.composing();
        let valid = state
            .tested
            .as_ref()
            .is_some_and(|draft| draft.host.matches(&label.value, &target.value));
        let gap = sky.metrics.gap(8.);
        let actions = || div().flex().items_center().flex_wrap().gap(gap);
        let mut bar = actions()
            .child(button(
                2,
                3,
                "ssh-test".into(),
                "",
                labels[0],
                Action::Test,
                incomplete,
            ))
            .child(button(
                2,
                4,
                "ssh-save".into(),
                "",
                labels[1],
                Action::Save,
                incomplete || !valid,
            ));
        if state.probing() {
            bar = bar.child(button(
                2,
                5,
                "ssh-cancel".into(),
                "",
                labels[4],
                Action::Cancel,
                false,
            ));
        }
        bar = bar.child(button(
            2,
            6,
            "ssh-reload".into(),
            "",
            labels[2],
            Action::Reload,
            false,
        ));
        let status = match state.active.as_ref().map(|(a, _)| a) {
            Some(Action::Test) => p.tr("正在测试连接…", "Testing connection…").into(),
            Some(Action::Save) => p
                .tr("正在重新握手并登记…", "Checking again and registering…")
                .into(),
            Some(_) => p.tr("正在更新…", "Updating…").into(),
            None if state.tested.is_some() && !valid => p
                .tr(
                    "测试已过期，请重新测试连接后再保存。",
                    "Test expired. Test the connection again before saving.",
                )
                .into(),
            None => state.notice.label(p),
        };
        let field = |title: &'static str, input: &Entity<Field>| {
            div()
                .flex()
                .flex_col()
                .min_w_0()
                .gap(sky.metrics.gap(4.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .child(Field::view(input, sky))
        };
        let mut list = div()
            .flex()
            .flex_col()
            .gap(gap)
            .px(gap)
            .child(field(p.tr("主机标识", "Host label"), &state.label))
            .child(field(p.tr("SSH 目标", "SSH target"), &state.target))
            .child(bar)
            .child(live_status("ssh-notice", status));
        if let Some(hosts) = &state.hosts {
            let enabled = hosts.list().iter().filter(|h| hosts.enabled(h)).count();
            let total = hosts.list().len();
            let summary = if p.english {
                format!("Enabled for sync · {enabled} / {total}")
            } else {
                format!("参与同步 · {enabled} / {total}")
            };
            list = list.child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .mt(gap)
                    .child(summary),
            );
            for (index, host) in hosts.list().iter().enumerate() {
                let name = &host.label;
                let contact = host
                    .last_contacted_at
                    .as_deref()
                    .unwrap_or(p.tr("暂无", "None"));
                let mut detail = format!(
                    "{} · {contact}",
                    p.tr("最近成功联系", "Last successful contact")
                );
                if host.last_error.as_deref().is_some_and(|e| !e.is_empty()) {
                    detail.push_str(p.tr(
                        " · 上次导入失败，请检查 SSH 和分片协议。",
                        " · Import failed. Check SSH and the shard protocol.",
                    ));
                }
                let row = 5 + index;
                let order = 8 + index as isize * 4;
                let toggle = toggle_label(p, hosts.enabled(host));
                let buttons = actions()
                    .child(button(
                        row,
                        order,
                        format!("ssh-{index}-toggle"),
                        name,
                        toggle,
                        Action::Toggle(index),
                        false,
                    ))
                    .child(button(
                        row,
                        order + 1,
                        format!("ssh-{index}-remove"),
                        name,
                        labels[3],
                        Action::Ask(index),
                        false,
                    ));
                let mut item = div()
                    .flex()
                    .flex_col()
                    .gap(gap)
                    .py(gap)
                    .border_t_1()
                    .border_color(rgb(sky.divider))
                    .child(
                        div()
                            .flex()
                            .gap(gap)
                            .justify_between()
                            .when(stack, |el| el.flex_col())
                            .child(
                                div()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(text!(name.clone())),
                                    )
                                    .child(
                                        div().text_color(rgb(sky.secondary)).child(text!(detail)),
                                    ),
                            )
                            .child(buttons),
                    );
                if state.confirm == Some(index) {
                    let warning = if p.english {
                        format!(
                            "Remove {name}? Sync will stop contacting this host. Imported history will remain."
                        )
                    } else {
                        format!("移除 {name}？同步将不再联系该主机，已导入的历史仍会保留。")
                    };
                    item = item.child(live_status("ssh-impact", warning)).child(
                        actions()
                            .child(button(
                                row,
                                order + 2,
                                "ssh-keep".into(),
                                "",
                                labels[4],
                                Action::Cancel,
                                false,
                            ))
                            .child(button(
                                row,
                                order + 3,
                                "ssh-confirm".into(),
                                "",
                                p.tr("确认移除", "Confirm removal"),
                                Action::Remove(index),
                                false,
                            )),
                    );
                }
                list = list.child(item);
            }
        }
        Reveal::child(list, focused, &pane.scroll[Category::Ssh as usize])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Element, accesskit};

    #[test]
    fn disabled_form_and_running_action_have_distinct_accessibility_states() {
        for active in [None, Some(Action::Test), Some(Action::Save)] {
            let mut node = accesskit::Node::new(accesskit::Role::Button);
            unavailable(div().id("ssh-save"), active).write_a11y_info(&mut node);
            assert!(node.is_disabled());
            assert_eq!(node.is_busy(), active.is_some());
        }
    }

    #[test]
    fn collapsed_search_finds_both_toggle_states() {
        for text in ["Enabled", "Disabled", "已启用", "已停用"] {
            assert!(Row::Ssh.matches(text), "{text}");
        }
    }
}
