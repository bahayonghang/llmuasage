use std::{collections::BTreeSet, fs};

use anyhow::{Result, ensure};
use fs4::FileExt;
use serde_json::{Value, json};

use super::{
    AppPaths, FILE_NAME, Host, INVALID, MAX_POLICY_BYTES, SharedPolicy, SourceKind, SourceLocation,
    host_identity, path_owner,
};

/// Stable categories for interactive editors. Lock contention still returns
/// an I/O error of kind WouldBlock. Document validation stays separate.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PolicyWriteError {
    #[error(
        "Cannot save sync-policy.json. Check permissions and retry. / 请检查共享配置写入权限后重试。"
    )]
    Write,
    #[error("sync-policy.json changed. Reload and retry. / 共享配置有外部变更，请重新加载后再试。")]
    Conflict,
}

const WRITE_ERROR: PolicyWriteError = PolicyWriteError::Write;
const CONFLICT: PolicyWriteError = PolicyWriteError::Conflict;

/// A finite list of fields that a client may edit. No raw JSON patching,
/// credential fields, account roots, host targets or watermarks.
pub enum PolicyChange {
    Enabled(BTreeSet<SourceKind>),
    Location(SourceKind, Option<SourceLocation>),
    RecentDays(Option<u32>),
    Parallelism(Option<usize>),
    Host(Host, bool),
    ForgetHost(String),
    QuotaEnabled(String, bool),
    QuotaTtl(u32),
}

/// Kept alive through the SQLite commit. A competing settings writer cannot
/// observe an uncommitted grant or change its identity between the two writes.
pub(crate) struct HostWriter<'a> {
    policy: &'a SharedPolicy,
    _lock: fs::File,
}

impl HostWriter<'_> {
    pub(crate) fn publish_host(
        &self,
        registrations: &[Host],
        host: &Host,
        enabled: Option<bool>,
    ) -> Result<()> {
        let mut changes = Vec::new();
        if !self.policy.has_host_map() {
            // First edit of a legacy profile must preserve the other active hosts.
            for other in registrations {
                if other.host_id != host.host_id && self.policy.host_enabled(other) {
                    changes.push(PolicyChange::Host(other.clone(), true));
                }
            }
        }
        changes.push(match enabled {
            Some(value) => PolicyChange::Host(host.clone(), value),
            None => PolicyChange::ForgetHost(host.host_id.clone()),
        });
        self.policy.save_locked(&changes).map(|_| ())
    }
}

impl SharedPolicy {
    fn writer_file(root: &std::path::Path) -> std::io::Result<fs::File> {
        fs::create_dir_all(root)?;
        fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(root.join("sync-policy.lock"))
    }

    pub(crate) fn writer_lock(root: &std::path::Path) -> Result<fs::File> {
        let file = Self::writer_file(root).map_err(|_| anyhow::anyhow!(WRITE_ERROR))?;
        FileExt::lock(&file).map_err(|_| anyhow::anyhow!(WRITE_ERROR))?;
        Ok(file)
    }

    pub(crate) fn try_host_writer(&self) -> std::io::Result<HostWriter<'_>> {
        let file = Self::writer_file(&self.root)?;
        file.try_lock()?;
        Ok(HostWriter {
            policy: self,
            _lock: file,
        })
    }

    /// Re-read under the same cross-process writer lock. Merge unrelated
    /// changes, reject conflicts, then validate the whole document before
    /// replacing it atomically. A damaged original is never auto-repaired.
    pub fn save(&self, changes: &[PolicyChange]) -> Result<Self> {
        let _lock = Self::writer_lock(&self.root)?;
        self.save_locked(changes)
    }

    /// Like `save`, but fail immediately if another client holds the lock.
    /// No edit remains queued when an interactive client reports a conflict.
    pub fn try_save(&self, changes: &[PolicyChange]) -> Result<Self> {
        let file = Self::writer_file(&self.root).map_err(|_| anyhow::anyhow!(WRITE_ERROR))?;
        file.try_lock().map_err(std::io::Error::from)?;
        self.save_locked(changes)
    }

    fn save_locked(&self, changes: &[PolicyChange]) -> Result<Self> {
        let current = Self::read_snapshot(&AppPaths::with_root(self.root.clone())?)?;
        ensure!(!self.existed || current.existed, CONFLICT);
        if changes
            .iter()
            .any(|change| matches!(change, PolicyChange::Host(..) | PolicyChange::ForgetHost(_)))
        {
            ensure!(self.has_host_map() == current.has_host_map(), CONFLICT);
        }
        let mut draft = current.raw.clone();
        for change in changes {
            change.apply(&self.raw, &current.raw, &mut draft)?;
        }
        let result = Self::parse(self.root.clone(), draft, true)?;
        if changes
            .iter()
            .any(|change| matches!(change, PolicyChange::Location(_, _)))
        {
            super::validate_discovery(&result.effective_locations(), |_| true)?;
        }
        let bytes = serde_json::to_vec_pretty(&result.raw)?;
        ensure!(bytes.len() as u64 <= MAX_POLICY_BYTES, INVALID);
        crate::integrations::replace_snapshot(&self.root.join(FILE_NAME), &bytes, current.existed)
            .map_err(|_| anyhow::anyhow!(WRITE_ERROR))?;
        Ok(result)
    }
}

impl PolicyChange {
    fn apply(&self, base: &Value, current: &Value, next: &mut Value) -> Result<()> {
        let (keys, value): (Vec<&str>, Option<Value>) = match self {
            Self::Enabled(enabled) => (vec!["sources", "enabled"], Some(json!(enabled))),
            Self::Location(source, setting) => {
                if let Some(location) = setting {
                    location.validate(path_owner(*source))?;
                }
                (
                    vec!["sources", "paths", path_owner(*source).as_str()],
                    setting.as_ref().map(serde_json::to_value).transpose()?,
                )
            }
            Self::RecentDays(value) => (vec!["sync", "recent_days"], value.map(Value::from)),
            Self::Parallelism(value) => (vec!["sync", "parallelism"], value.map(Value::from)),
            Self::QuotaEnabled(id, value) => (vec!["quota", "providers", id], Some(json!(value))),
            Self::QuotaTtl(value) => (vec!["quota", "ttl_seconds"], Some(json!(value))),
            Self::Host(host, enabled) => {
                ensure!(
                    host.transport == "ssh" && host.ssh_target.is_some(),
                    INVALID
                );
                let mut entry = current["ssh"]["hosts"][&host.host_id].clone();
                entry["enabled"] = json!(enabled);
                entry["identity"] = json!(host_identity(host));
                (vec!["ssh", "hosts", &host.host_id], Some(entry))
            }
            Self::ForgetHost(id) => (vec!["ssh", "hosts", id], None),
        };
        let (field, parents) = keys.split_last().expect("policy field");
        let read = |doc: &Value| {
            parents
                .iter()
                .fold(doc, |obj, k| &obj[*k])
                .get(*field)
                .cloned()
        };
        ensure!(read(base) == read(current), CONFLICT);
        let mut cursor = next;
        for key in parents {
            cursor = &mut cursor[*key];
        }
        if let Some(value) = value {
            cursor[*field] = value;
        } else if let Some(object) = cursor.as_object_mut() {
            object.remove(*field);
        } else {
            *cursor = json!({});
        }
        Ok(())
    }
}
