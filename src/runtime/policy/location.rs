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
