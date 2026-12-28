//! Explicit, passive metadata probe. Only a path-free summary leaves this module.
use std::{fs, io::ErrorKind, path::PathBuf};

use super::{SharedPolicy, SourceLocation};
use crate::{SourceKind, Store, integrations, parsers::source_files, util::resolve_home_dir};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocationStatus {
    Found,
    Missing,
    Unreadable,
}

#[derive(Debug, Clone, Copy)]
pub struct SourceInspection {
    pub status: LocationStatus,
    /// None means the ledger could not be checked.
    pub legacy: Option<bool>,
}

impl SharedPolicy {
    pub fn inspect_source(&self, source: SourceKind) -> SourceInspection {
        let location = self.effective_location(source);
        let candidates = probe_paths(source, location);
        let mut status = LocationStatus::Missing;
        for (path, file) in candidates {
            match fs::metadata(&path) {
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Ok(m) if file && m.is_file() && fs::File::open(&path).is_ok() => {
                    status = LocationStatus::Found
                }
                Ok(m) if !file && m.is_dir() && fs::read_dir(&path).is_ok() => {
                    status = LocationStatus::Found
                }
                _ => {
                    status = LocationStatus::Unreadable;
                    break;
                }
            }
        }
        let db = self.root.join("llmusage.db");
        let legacy = if !db.try_exists().unwrap_or(true) {
            Some(false)
        } else {
            rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .ok()
                .and_then(|conn| Store::has_legacy_token_accounting_in(&conn, source).ok())
        };
        SourceInspection { status, legacy }
    }
}

/// The same input roots used for detection, without listing a directory or
/// opening the database of an excluded source.
pub(crate) fn input_roots(source: SourceKind, location: Option<SourceLocation>) -> Vec<PathBuf> {
    if source == SourceKind::Opencode {
        return location.map(|loc| loc.paths().to_vec()).unwrap_or_else(|| {
            integrations::opencode::candidate_storage_dirs(&resolve_home_dir())
        });
    }
    probe_paths(source, location)
        .into_iter()
        .map(|(path, _)| path)
        .collect()
}

fn probe_paths(source: SourceKind, location: Option<SourceLocation>) -> Vec<(PathBuf, bool)> {
    let home = resolve_home_dir();
    let root = |fallback: &str| {
        location
            .as_ref()
            .map(|v| v.paths()[0].clone())
            .unwrap_or_else(|| home.join(fallback))
    };
    let path = match source {
        SourceKind::Codex => root(".codex").join("sessions"),
        SourceKind::Claude => root(".claude/projects"),
        SourceKind::KimiCode => root(".kimi-code").join("sessions"),
        SourceKind::Grok => root(".grok").join("sessions"),
        SourceKind::DeepseekHarness => root(".dsh").join("sessions"),
        SourceKind::Antigravity => root(".gemini").join("antigravity-cli/conversations"),
        SourceKind::AntigravityIde => root(".gemini").join("antigravity-ide/conversations"),
        SourceKind::AntigravityApp => root(".gemini").join("antigravity/conversations"),
        SourceKind::Omp => root(".omp/agent/sessions"),
        SourceKind::Pi | SourceKind::Cindy => {
            let paths = if let Some(SourceLocation::Folders(paths)) = location {
                paths
            } else if source == SourceKind::Pi {
                source_files::pi_session_roots()
            } else {
                source_files::cindy_session_roots()
            };
            return paths.into_iter().map(|path| (path, false)).collect();
        }
        SourceKind::Opencode => return vec![(integrations::opencode::parser_db(location), true)],
        SourceKind::Zcode => return vec![(root(".zcode").join("cli/db/db.sqlite"), true)],
    };
    vec![(path, false)]
}
