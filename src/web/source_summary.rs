use std::{ffi::OsStr, path::Path};

use serde::Serialize;

use crate::{
    domain::platform_monitor::{
        PlatformProbeStatus, probe_platform_descriptor, registered_platform_monitors,
    },
    error::Result,
    models::SourceKind,
    query::Dashboard,
    registry::registered_source_descriptors,
    util::resolve_home_dir,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum LocalEvidence {
    Installed,
    Detected,
}

#[derive(Clone, Serialize)]
pub(super) struct SourceEvidence {
    source: &'static str,
    last_event_at: Option<String>,
    local_evidence: Option<LocalEvidence>,
}

pub(super) fn load(dashboard: &Dashboard) -> Result<Vec<SourceEvidence>> {
    let history = dashboard.source_last_events()?;
    let home = resolve_home_dir();
    let search_path = std::env::var_os("PATH").unwrap_or_default();
    Ok(registered_source_descriptors()
        .iter()
        .filter_map(|descriptor| {
            let last_event_at = history.get(descriptor.stable_id).cloned().flatten();
            let local_evidence = local_evidence(descriptor.kind, &home, &search_path);
            (local_evidence.is_some() || last_event_at.is_some()).then_some(SourceEvidence {
                source: descriptor.stable_id,
                last_event_at,
                local_evidence,
            })
        })
        .collect())
}

fn local_evidence(source: SourceKind, home: &Path, search_path: &OsStr) -> Option<LocalEvidence> {
    // These launchers have unambiguous names. Other sources can still report
    // known data roots; hook registrations and imported hosts are not installs.
    let launcher = match source {
        SourceKind::Codex => Some("codex"),
        SourceKind::Claude => Some("claude"),
        SourceKind::Opencode => Some("opencode"),
        _ => None,
    };
    if let Some(name) = launcher
        && std::env::split_paths(search_path)
            .filter(|dir| dir.is_absolute())
            .any(|dir| launcher_exists(&dir, name))
    {
        return Some(LocalEvidence::Installed);
    }
    registered_platform_monitors()
        .iter()
        .filter(|monitor| monitor.source_kind == Some(source))
        .any(|monitor| {
            probe_platform_descriptor(monitor, home).status == PlatformProbeStatus::Detected
        })
        .then_some(LocalEvidence::Detected)
}

#[cfg(windows)]
fn launcher_exists(dir: &Path, name: &str) -> bool {
    ["exe", "cmd", "bat"]
        .iter()
        .any(|ext| dir.join(name).with_extension(ext).is_file())
}

#[cfg(unix)]
fn launcher_exists(dir: &Path, name: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    dir.join(name)
        .metadata()
        .is_ok_and(|stat| stat.is_file() && stat.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directory_evidence_and_executable_evidence_are_distinct() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path();
        let bin = home.join("bin");
        std::fs::create_dir(&bin)?;
        assert_eq!(
            local_evidence(SourceKind::Claude, home, bin.as_os_str()),
            None
        );
        std::fs::create_dir_all(home.join(".claude/projects"))?;
        assert_eq!(
            local_evidence(SourceKind::Claude, home, bin.as_os_str()),
            Some(LocalEvidence::Detected)
        );
        #[cfg(windows)]
        std::fs::write(bin.join("claude.cmd"), "@exit /b 0")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let path = bin.join("claude");
            std::fs::write(&path, "#!/bin/sh\n")?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
        }
        assert_eq!(
            local_evidence(SourceKind::Claude, home, bin.as_os_str()),
            Some(LocalEvidence::Installed)
        );
        Ok(())
    }
}
