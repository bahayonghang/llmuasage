//! Parser locations are independent of authentication and monitoring roots.
use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
};

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

use crate::SourceKind;

use super::INVALID;

/// Folders have the same meaning as each parser’s existing environment override.
/// Claude takes its projects directory, OMP its sessions directory.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceLocation {
    Folders(Vec<PathBuf>),
    File(PathBuf),
}

pub fn path_owner(source: SourceKind) -> SourceKind {
    if source.is_antigravity() {
        SourceKind::Antigravity
    } else {
        source
    }
}

impl SourceLocation {
    pub fn paths(&self) -> &[PathBuf] {
        match self {
            Self::Folders(paths) => paths,
            Self::File(path) => std::slice::from_ref(path),
        }
    }

    pub(super) fn validate(&self, source: SourceKind) -> Result<()> {
        ensure!(source == path_owner(source), INVALID);
        let limit = if matches!(source, SourceKind::Pi | SourceKind::Cindy) {
            16
        } else {
            1
        };
        ensure!((1..=limit).contains(&self.paths().len()), INVALID);
        ensure!(
            matches!(self, Self::Folders(_)) || source == SourceKind::Opencode,
            INVALID
        );
        for path in self.paths() {
            let text = path.to_str().ok_or_else(|| anyhow::anyhow!(INVALID))?;
            ensure!(
                path.is_absolute()
                    && !path.components().any(|c| c == Component::ParentDir)
                    && !text.chars().any(char::is_control)
                    && !text.starts_with(r"\\")
                    && !text.starts_with("//"),
                INVALID
            );
        }
        Ok(())
    }
}

fn key(path: &Path) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(path.to_string_lossy().to_lowercase())
    } else {
        path.to_owned()
    }
}

pub(super) fn validate_locations(locations: &BTreeMap<SourceKind, SourceLocation>) -> Result<()> {
    let mut roots: Vec<PathBuf> = Vec::new();
    for (source, location) in locations {
        location.validate(*source)?;
        for path in location.paths() {
            let path = key(path);
            ensure!(
                !roots
                    .iter()
                    .any(|other| other.starts_with(&path) || path.starts_with(other)),
                INVALID
            );
            roots.push(path);
        }
    }
    Ok(())
}

/// Compare parser inputs, not product homes. For example the three Gemini
/// products own disjoint conversation directories under their shared home.
/// Canonicalization only resolves aliases. Never enumerate inactive inputs.
pub(crate) fn validate_discovery(
    locations: &BTreeMap<SourceKind, SourceLocation>,
    selected: impl Fn(SourceKind) -> bool,
) -> Result<()> {
    let mut seen: Vec<(SourceKind, PathBuf)> = Vec::new();
    for descriptor in crate::registry::registered_source_descriptors()
        .iter()
        .filter(|d| d.capabilities.parser)
    {
        let source = descriptor.kind;
        let mut current = Vec::new();
        for path in super::input_roots(source, locations.get(&source).cloned()) {
            let raw = key(&path);
            let resolved = if !path.to_string_lossy().starts_with(['\\', '/']) || !cfg!(windows) {
                std::fs::canonicalize(&path).ok().map(|value| key(&value))
            } else {
                None
            };
            let keys = std::iter::once(raw).chain(resolved).collect::<Vec<_>>();
            for candidate in &keys {
                ensure!(
                    !seen.iter().chain(&current).any(|(other, prior)| {
                        (selected(source) || selected(*other))
                            && (candidate.starts_with(prior) || prior.starts_with(candidate))
                    }),
                    INVALID
                );
            }
            current.extend(keys.into_iter().map(|key| (source, key)));
        }
        seen.extend(current);
    }
    Ok(())
}

/// Environment paths are process-local. They never change source enablement or
/// the saved document, and are used only by the passive parser.
pub fn environment_location(source: SourceKind) -> Option<SourceLocation> {
    let env = |key: &str| std::env::var_os(key).filter(|v| !v.is_empty());
    let key = match source {
        SourceKind::Codex => "CODEX_HOME",
        SourceKind::Claude | SourceKind::Omp => return None,
        SourceKind::Antigravity | SourceKind::AntigravityIde | SourceKind::AntigravityApp => {
            "GEMINI_CLI_HOME"
        }
        SourceKind::Grok => "GROK_HOME",
        SourceKind::KimiCode => "KIMI_CODE_HOME",
        SourceKind::Zcode => "ZCODE_HOME",
        SourceKind::DeepseekHarness => "DSH_HOME",
        SourceKind::Opencode => {
            if let Some(file) = env("OPENCODE_DB") {
                return Some(SourceLocation::File(file.into()));
            }
            "OPENCODE_HOME"
        }
        SourceKind::Pi | SourceKind::Cindy => {
            let key = if source == SourceKind::Pi {
                "PI_AGENT_DIR"
            } else {
                "LLMUSAGE_CINDY_SESSION_DIRS"
            };
            let folders: Vec<_> = env(key)?
                .to_string_lossy()
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .collect();
            return (!folders.is_empty()).then_some(SourceLocation::Folders(folders));
        }
    };
    Some(SourceLocation::Folders(vec![env(key)?.into()]))
}
