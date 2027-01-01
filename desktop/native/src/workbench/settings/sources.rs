//! Shared passive sources. No file access or credential probing while drawing.
use std::{collections::BTreeMap, sync::Arc};

use gpui::{Context, Div, FontWeight, SharedString, Window, div, prelude::*, px, rgb, text};
use llmusage::{
    SourceKind,
    registry::{registered_platform_monitors, registered_source_descriptors},
    runtime::policy::{
        LocationStatus, PolicyChange, SharedPolicy, SourceInspection, SourceLocation,
        environment_location,
    },
};

use super::{Form, Pane, Preferences, Row, Sky, Workbench, live_status};
use crate::workbench::controls::{Reveal, Unavailable};

#[derive(Default)]
pub(super) struct SourcePane {
    snapshot: Option<Arc<SharedPolicy>>,
    operation: Arc<()>,
    health: BTreeMap<SourceKind, SourceInspection>,
    busy: bool,
    conflict: bool,
    saved: bool,
}

impl SourcePane {
    pub(super) fn loading(&self) -> bool {
        self.busy
    }
}

#[derive(Clone)]
pub(super) enum Action {
    Reload,
    Detect,
    Toggle(SourceKind),
    All(bool),
    Path(SourceKind, Option<SourceLocation>),
    RemoveFolder(SourceKind, usize),
}

struct SourceLabels {
    reload: &'static str,
    detect: &'static str,
    enable_all: &'static str,
    disable_all: &'static str,
    enabled: &'static str,
    disabled: &'static str,
    folder: &'static str,
    add: &'static str,
    remove: &'static str,
    file: &'static str,
    auto: &'static str,
}

fn labels(p: Preferences) -> SourceLabels {
    SourceLabels {
        reload: p.tr("重新加载", "Reload"),
        detect: p.tr("检测路径", "Check paths"),
        enable_all: p.tr("全部启用", "Enable all"),
        disable_all: p.tr("全部停用", "Disable all"),
        enabled: p.tr("已启用", "Enabled"),
        disabled: p.tr("已停用", "Disabled"),
        folder: p.tr("选目录", "Folder"),
        add: p.tr("添加目录", "Add folder"),
        remove: p.tr("移除目录", "Remove folder"),
        file: p.tr("选文件", "File"),
        auto: p.tr("恢复自动", "Use default"),
    }
}

pub(super) fn action_labels(p: Preferences) -> Vec<&'static str> {
    let labels = labels(p);
    vec![
        labels.reload,
        labels.detect,
        labels.enable_all,
        labels.disable_all,
        labels.enabled,
        labels.disabled,
        labels.folder,
        labels.add,
        labels.remove,
        labels.file,
        labels.auto,
    ]
}

fn filter(name: &str, id: &str, needle: &str) -> bool {
    name.to_lowercase().contains(needle) || id.contains(needle)
}

pub(super) fn matches_source(needle: &str) -> bool {
    registered_platform_monitors()
        .iter()
        .any(|entry| filter(entry.display_name, entry.platform_id, needle))
}

fn multiple(source: SourceKind) -> bool {
    matches!(source, SourceKind::Pi | SourceKind::Cindy)
}

fn changed(policy: &SharedPolicy, action: Action) -> Option<SharedPolicy> {
    let mut selected = policy.enabled_sources().clone();
    let update = match action {
        Action::Toggle(source) => {
            if !selected.remove(&source) {
                selected.insert(source);
            }
            PolicyChange::Enabled(selected)
        }
        Action::All(true) => PolicyChange::Enabled(
            registered_source_descriptors()
                .iter()
                .filter(|r| r.capabilities.parser)
                .map(|r| r.kind)
                .collect(),
        ),
        Action::All(false) => PolicyChange::Enabled(Default::default()),
        Action::Path(source, Some(SourceLocation::Folders(added))) if multiple(source) => {
            let mut paths = policy
                .location(source)
                .map(|loc| loc.paths().to_vec())
                .unwrap_or_default();
            paths.extend(added);
            PolicyChange::Location(source, Some(SourceLocation::Folders(paths)))
        }
        Action::RemoveFolder(source, index) => {
            let mut paths = policy.location(source)?.paths().to_vec();
            // Removing the only override would silently resume automatic discovery.
            if !multiple(source) || paths.len() < 2 || index >= paths.len() {
                return None;
            }
            paths.remove(index);
            PolicyChange::Location(source, Some(SourceLocation::Folders(paths)))
        }
        Action::Path(source, location) => PolicyChange::Location(source, location),
        Action::Reload | Action::Detect => return None,
    };
    policy.save(&[update]).ok()
}

impl Workbench {
    pub(super) fn request_sources(&mut self, action: Action, cx: &mut Context<Self>) {
        let Some(pane) = self.settings.as_mut() else {
            return;
        };
        let state = &mut pane.sources;
        if state.busy {
            return;
        }
        let previous = state.snapshot.clone();
        let paths = self.paths.clone();
        state.operation = Arc::new(());
        let operation = state.operation.clone();
        state.busy = true;
        let inspect = matches!(action, Action::Detect);
        let editing = !matches!(action, Action::Reload | Action::Detect);
        let job = cx.background_spawn(async move {
            let policy = if editing {
                previous.and_then(|p| changed(&p, action))
            } else {
                SharedPolicy::load(&paths).ok()
            };
            let mut health = BTreeMap::new();
            if inspect && let Some(policy) = &policy {
                for source in registered_source_descriptors()
                    .iter()
                    .filter(|d| d.capabilities.parser)
                {
                    health.insert(source.kind, policy.inspect_source(source.kind));
                }
            }
            (policy, health)
        });
        cx.spawn(async move |this, cx| {
            let (result, health) = job.await;
            let _ = this.update(cx, |view, cx| {
                let Some(pane) = view.settings.as_mut() else {
                    return;
                };
                let state = &mut pane.sources;
                if !Arc::ptr_eq(&state.operation, &operation) {
                    return;
                }
                state.busy = false;
                state.conflict = editing && result.is_none();
                state.saved = editing && result.is_some();
                if !state.conflict {
                    state.snapshot = result.map(Arc::new);
                    state.health = health;
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn choose_path(
        &mut self,
        source: SourceKind,
        file: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(state) = self.settings.as_mut().map(|pane| &mut pane.sources) else {
            return;
        };
        if state.busy {
            return;
        }
        // A later dialog, reload, edit or recreated settings pane invalidates this result.
        state.operation = Arc::new(());
        let operation = state.operation.clone();
        let p = self.prefs;
        let dialog = crate::platform::source_picker::prompt(
            window,
            file,
            if file {
                p.tr("选择数据库", "Select database")
            } else {
                p.tr("选择目录", "Select folder")
            },
        );
        cx.spawn(async move |this, cx| {
            let selected = match dialog {
                Ok(receiver) => receiver.recv().await.ok().and_then(Result::ok),
                Err(_) => None,
            };
            let Some(Some(path)) = selected else {
                if selected.is_none() {
                    let _ = this.update(cx, |view, cx| {
                        if let Some(pane) = view.settings.as_mut()
                            && Arc::ptr_eq(&pane.sources.operation, &operation)
                        {
                            pane.sources.conflict = true;
                            cx.notify();
                        }
                    });
                }
                return;
            };
            let location = if file {
                SourceLocation::File(path)
            } else {
                SourceLocation::Folders(vec![path])
            };
            let _ = this.update(cx, |view, cx| {
                if view
                    .settings
                    .as_ref()
                    .is_some_and(|p| Arc::ptr_eq(&p.sources.operation, &operation))
                {
                    view.request_sources(Action::Path(source, Some(location)), cx);
                }
            });
        })
        .detach();
    }
}

fn path_hint(source: SourceKind, p: Preferences) -> &'static str {
    match source {
        SourceKind::Pi | SourceKind::Cindy => p.tr(
            "会话目录 · 按添加顺序编号，最多 16 个",
            "Session folders · up to 16 in order added",
        ),
        SourceKind::Omp => p.tr("会话目录", "Sessions folder"),
        SourceKind::Claude => p.tr("项目目录", "Projects folder"),
        SourceKind::Opencode => p.tr("存储目录或数据库文件", "Storage folder or database"),
        SourceKind::Antigravity | SourceKind::AntigravityApp | SourceKind::AntigravityIde => p.tr(
            "三个产品共用 Gemini 根目录",
            "Shared Gemini root for all three products",
        ),
        _ => p.tr("工具根目录", "Tool home folder"),
    }
}

fn source_detail(
    state: &SourcePane,
    policy: &SharedPolicy,
    source: SourceKind,
    p: Preferences,
) -> String {
    let selection = match policy.location(source) {
        Some(SourceLocation::Folders(folders)) => format!(
            "{} × {}",
            p.tr("自定义目录", "Custom folder"),
            folders.len()
        ),
        Some(SourceLocation::File(_)) => p.tr("自定义文件", "Custom file").to_owned(),
        None => p.tr("自动发现", "Automatic").to_owned(),
    };
    let mut parts = vec![selection, path_hint(source, p).to_owned()];
    if environment_location(source).is_some() {
        parts.push(p.tr("环境变量优先", "Environment override active").into());
    }
    if let Some(probe) = state.health.get(&source) {
        parts.push(
            match probe.status {
                LocationStatus::Found => p.tr("已发现", "Found"),
                LocationStatus::Missing => p.tr("未发现", "Not found"),
                LocationStatus::Unreadable => p.tr("无法读取", "Unreadable"),
            }
            .into(),
        );
        match probe.legacy {
            Some(true) => parts.push(p.tr("旧口径历史受保护", "Legacy history protected").into()),
            None => parts.push(p.tr("历史状态未知", "History status unknown").into()),
            Some(false) => {}
        }
    }
    parts.join(" · ")
}

#[derive(Clone)]
enum Command {
    Run(Action),
    Browse(SourceKind, bool),
}

impl Workbench {
    pub(super) fn source_list(
        &self,
        pane: &Pane,
        sky: Sky,
        stack: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.prefs;
        let state = &pane.sources;
        let mut focused = None;
        let mut folder_focus = None;
        let mut button = |index: usize,
                          id: String,
                          name: &str,
                          label: &str,
                          selected: bool,
                          command: Command| {
            let key = SharedString::from(id);
            let focus = pane.form_stop(Form::Sources, key.clone(), 0, cx);
            if matches!(command, Command::Browse(_, false)) {
                folder_focus = Some(focus.clone());
            }
            // A removal may make its own button disappear.
            let after = if matches!(command, Command::Run(Action::RemoveFolder(_, _))) {
                folder_focus.as_ref().unwrap_or(&focus).clone()
            } else {
                focus.clone()
            };
            if self.reveal.targets(&focus) {
                focused = Some(index);
            }
            let accessible = if name.is_empty() {
                label.to_owned()
            } else {
                format!("{name} · {label}")
            };
            let control =
                super::super::filters::action(key.clone(), label.to_owned(), 0, selected, sky)
                    .min_h(sky.metrics.target().max(px(45.)))
                    .min_w(sky.metrics.target().max(px(45.)))
                    .track_focus(&focus)
                    .accessibility_id(key)
                    .aria_label(accessible)
                    .when(matches!(command, Command::Run(Action::Toggle(_))), |item| {
                        item.role(gpui::Role::CheckBox).aria_toggled(if selected {
                            gpui::Toggled::True
                        } else {
                            gpui::Toggled::False
                        })
                    })
                    .active(move |s| s.border_color(rgb(sky.focus)));
            if state.busy {
                return Unavailable(control.cursor_not_allowed(), true).into_any_element();
            }
            control
                .on_click(cx.listener(move |view, _, window: &mut Window, cx| {
                    window.focus(&after, cx);
                    match &command {
                        Command::Run(action) => view.request_sources(action.clone(), cx),
                        Command::Browse(source, file) => {
                            view.choose_path(*source, *file, window, cx)
                        }
                    }
                }))
                .into_any_element()
        };
        let labels = labels(p);
        let mut bar = div()
            .flex()
            .items_center()
            .gap(sky.metrics.gap(8.))
            .flex_wrap()
            .child(button(
                0,
                "source-reload".into(),
                "",
                labels.reload,
                false,
                Command::Run(Action::Reload),
            ));
        if state.snapshot.is_some() {
            for (id, label, action) in [
                ("source-detect", labels.detect, Action::Detect),
                ("source-all", labels.enable_all, Action::All(true)),
                ("source-none", labels.disable_all, Action::All(false)),
            ] {
                bar = bar.child(button(0, id.into(), "", label, false, Command::Run(action)));
            }
        }
        let status = if state.busy {
            p.tr("正在处理…", "Working…")
        } else if state.conflict {
            p.tr(
                "未保存。请重新加载，检查路径是否重复或冲突，再重试。",
                "Not saved. Reload and check for duplicate or conflicting paths before retrying.",
            )
        } else if state.snapshot.is_none() {
            p.tr(
                "无法读取 sync-policy.json。请修复或还原版本 1 的配置，再重新加载。",
                "Cannot read sync-policy.json. Restore a valid version 1 copy and reload.",
            )
        } else if state.saved {
            p.tr("已保存，下次同步生效。", "Saved for the next sync.")
        } else {
            p.tr(
                "仅被动读取用量文件。不会修改登录或第三方配置。",
                "Reads usage files only. Login and third-party settings stay unchanged.",
            )
        };
        let mut list = div()
            .flex()
            .flex_col()
            .gap(sky.metrics.gap(8.))
            .child(bar)
            .child(live_status("source-status", status));
        let Some(policy) = &state.snapshot else {
            return list;
        };
        let raw = pane.search.read(cx).value.trim().to_lowercase();
        // 只有按来源名搜索并跳转到这里时才筛选。其他跳转仍保留搜索词。
        let filter_name = pane.jump == Some(Row::Sources) && matches_source(&raw);
        let needle = if filter_name { raw.as_str() } else { "" };
        let count = policy.enabled_sources().len();
        let label = if p.english {
            format!("Passive sources · {count} enabled")
        } else {
            format!("被动来源 · 已启用 {count} 项")
        };
        list = list.child(div().font_weight(FontWeight::SEMIBOLD).child(text!(label)));
        let mut row = 3;
        for spec in registered_source_descriptors()
            .iter()
            .filter(|d| d.capabilities.parser && filter(d.display_name, d.stable_id, needle))
        {
            let source = spec.kind;
            let enabled = policy.enabled_sources().contains(&source);
            let id = spec.stable_id;
            let name = spec.display_name;
            let mut commands = div().flex().flex_wrap().gap(sky.metrics.gap(8.));
            let mut control = |kind: &str, label: &str, selected, command| {
                button(
                    row,
                    format!("source-{id}-{kind}"),
                    name,
                    label,
                    selected,
                    command,
                )
            };
            let toggle = if enabled {
                labels.enabled
            } else {
                labels.disabled
            };
            commands = commands
                .child(control(
                    "toggle",
                    toggle,
                    enabled,
                    Command::Run(Action::Toggle(source)),
                ))
                .child(control(
                    "folder",
                    if multiple(source) {
                        labels.add
                    } else {
                        labels.folder
                    },
                    false,
                    Command::Browse(source, false),
                ));
            if source == SourceKind::Opencode {
                commands = commands.child(control(
                    "file",
                    labels.file,
                    false,
                    Command::Browse(source, true),
                ));
            }
            commands = commands.child(control(
                "auto",
                labels.auto,
                false,
                Command::Run(Action::Path(source, None)),
            ));
            list = list.child(
                div()
                    .id(SharedString::from(format!("source-{id}-row")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(sky.metrics.gap(8.))
                    .when(stack, |el| el.flex_col().items_start())
                    .min_h(sky.metrics.px(64.).max(px(64.)))
                    .py(sky.metrics.gap(8.))
                    .border_t_1()
                    .border_color(rgb(sky.divider))
                    .child(
                        div()
                            .min_w_0()
                            .when(!stack, |el| el.flex_1())
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                            .child(
                                div()
                                    .text_color(rgb(sky.secondary))
                                    .child(text!(source_detail(state, policy, source, p))),
                            ),
                    )
                    .child(commands),
            );
            row += 1;
            if multiple(source)
                && let Some(SourceLocation::Folders(folders)) = policy.location(source)
                && folders.len() > 1
            {
                // Keep the focus reveal target bounded even at the largest text scale.
                for start in (0..folders.len()).step_by(4) {
                    let mut removals = div()
                        .flex()
                        .flex_wrap()
                        .gap(sky.metrics.gap(8.))
                        .justify_end();
                    for index in start..(start + 4).min(folders.len()) {
                        removals = removals.child(button(
                            row,
                            format!("source-{id}-remove-{index}"),
                            name,
                            &format!("{} {}", labels.remove, index + 1),
                            false,
                            Command::Run(Action::RemoveFolder(source, index)),
                        ));
                    }
                    list = list.child(removals);
                    row += 1;
                }
            }
        }
        let monitors = registered_platform_monitors()
            .iter()
            .filter(|e| e.source_kind.is_none() && filter(e.display_name, e.platform_id, needle))
            .map(|e| e.display_name)
            .collect::<Vec<_>>();
        if !monitors.is_empty() {
            list = list
                .child(
                    sky.section(p.tr("仅监测 · 不参与同步", "Monitor only · excluded from sync")),
                )
                .child(
                    div()
                        .text_color(rgb(sky.secondary))
                        .child(text!(monitors.join(" · "))),
                );
        }
        Reveal::child(
            list,
            focused,
            &pane.scroll[Row::Sources.category() as usize],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use llmusage::AppPaths;

    #[test]
    fn folder_picker_appends_unique_session_roots_without_enabling_them() -> anyhow::Result<()> {
        for source in [SourceKind::Pi, SourceKind::Cindy] {
            let root = tempfile::tempdir()?;
            let paths = AppPaths::with_root(root.path().to_owned())?;
            let off = changed(&SharedPolicy::load(&paths)?, Action::All(false)).unwrap();
            let one = root.path().join("opaque-first");
            let two = root.path().join("opaque-second");
            let add = |path| Action::Path(source, Some(SourceLocation::Folders(vec![path])));
            let first = changed(&off, add(one.clone())).unwrap();
            let both = changed(&first, add(two.clone())).unwrap();
            assert_eq!(
                both.location(source).unwrap().paths(),
                [one.clone(), two.clone()]
            );
            assert!(changed(&both, add(one.clone())).is_none());
            assert!(changed(&both, add(one.join("overlap"))).is_none());
            assert!(changed(&first, add(one.join("new"))).is_none());
            assert!(both.enabled_sources().is_empty());
            let remaining = changed(&both, Action::RemoveFolder(source, 0)).unwrap();
            assert_eq!(remaining.location(source).unwrap().paths(), [two]);
            assert!(changed(&remaining, Action::RemoveFolder(source, 0)).is_none());
            assert!(changed(&both, Action::RemoveFolder(source, 1)).is_none());
            let restored = changed(&remaining, Action::Path(source, None)).unwrap();
            assert!(restored.location(source).is_none());
        }
        Ok(())
    }

    #[test]
    fn path_actions_share_a_gemini_root_and_do_not_change_enablement() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let paths = AppPaths::with_root(root.path().to_owned())?;
        let loaded = SharedPolicy::load(&paths)?;
        let off = changed(&loaded, Action::All(false)).unwrap();
        let private = root.path().join("private-root");
        let selected = changed(
            &off,
            Action::Path(
                SourceKind::AntigravityIde,
                Some(SourceLocation::Folders(vec![private.clone()])),
            ),
        )
        .unwrap();
        for kind in [
            SourceKind::Antigravity,
            SourceKind::AntigravityApp,
            SourceKind::AntigravityIde,
        ] {
            assert_eq!(
                selected.location(kind).unwrap().paths(),
                std::slice::from_ref(&private)
            );
        }
        assert!(selected.enabled_sources().is_empty());
        assert!(changed(&off, Action::Path(SourceKind::AntigravityApp, None)).is_none());
        let cleared = changed(&selected, Action::Path(SourceKind::AntigravityApp, None)).unwrap();
        assert!(cleared.location(SourceKind::AntigravityIde).is_none());
        let on = changed(&cleared, Action::All(true)).unwrap();
        assert_eq!(on.enabled_sources(), loaded.enabled_sources());
        Ok(())
    }
}
