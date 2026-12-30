//! Shared per-runtime policy. A missing document keeps the original defaults.
mod inspect;
mod json;
mod location;
pub(crate) use inspect::input_roots;
pub use inspect::{LocationStatus, SourceInspection};
pub(crate) use location::validate_discovery;
mod save;
pub use location::{SourceLocation, environment_location, path_owner};
pub use save::{PolicyChange, PolicyWriteError};

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{ErrorKind, Read},
    path::PathBuf,
};

use anyhow::{Result, ensure};
use serde_json::{Value, json};

use crate::{
    AppPaths, SourceKind, registry,
    store::Host,
    sync::{MAX_RECENT_DAYS, MAX_SYNC_PARALLELISM},
};

pub const MAX_POLICY_BYTES: u64 = 1024 * 1024;
pub const MAX_QUOTA_TTL_SECONDS: u32 = 86400;
pub const DEFAULT_QUOTA_TTL_SECONDS: u32 = 300;
pub const MIN_QUOTA_TTL_SECONDS: u32 = 60;
pub const PROVIDERS: [&str; 4] = ["claude", "kimi", "grok", "codex"];

pub const FILE_NAME: &str = "sync-policy.json";
pub(crate) const INVALID: &str = "Cannot read sync-policy.json. Restore a valid version 1 copy before retrying. / 请先修复或还原版本 1 的共享配置。";

/// A validated snapshot bound to the root it came from. Never log raw settings.
#[derive(Clone)]
pub struct SharedPolicy {
    root: PathBuf,
    raw: Value,
    existed: bool,
    admitted_hosts: Option<BTreeSet<String>>,
    enabled: BTreeSet<SourceKind>,
    locations: BTreeMap<SourceKind, SourceLocation>,
}

impl SharedPolicy {
    pub fn load(paths: &AppPaths) -> Result<Self> {
        Self::read_consistent(paths, true)
    }

    /// Like `load`, but immediately fails when another client is replacing
    /// this policy. Use for interactive operations that must remain cancellable.
    pub fn try_load(paths: &AppPaths) -> Result<Self> {
        Self::read_consistent(paths, false)
    }

    fn read_consistent(paths: &AppPaths, wait: bool) -> Result<Self> {
        // A Windows replacement can temporarily lose the old name. Readers
        // must wait for repair and never turn a disappearing file into defaults,
        // including when a manual snapshot predates the first writer lock.
        let path = paths.root_dir.join(FILE_NAME);
        let existed = match fs::symlink_metadata(&path) {
            Ok(_) => true,
            Err(error) if error.kind() == ErrorKind::NotFound => false,
            Err(_) => anyhow::bail!(INVALID),
        };
        let _lock = match fs::File::open(paths.root_dir.join("sync-policy.lock")) {
            Ok(file) => {
                if wait {
                    fs4::FileExt::lock_shared(&file).map_err(|_| anyhow::anyhow!(INVALID))?;
                } else {
                    file.try_lock_shared().map_err(std::io::Error::from)?;
                }
                Some(file)
            }
            Err(error) if error.kind() == ErrorKind::NotFound => None,
            Err(_) => anyhow::bail!(INVALID),
        };
        let policy = Self::read_snapshot(paths)?;
        ensure!(!existed || policy.existed, INVALID);
        Ok(policy)
    }

    pub(crate) fn read_snapshot(paths: &AppPaths) -> Result<Self> {
        let root = paths.root_dir.clone();
        let path = root.join(FILE_NAME);
        ensure!(
            !crate::integrations::snapshot_pending(&path).map_err(|_| anyhow::anyhow!(INVALID))?,
            INVALID
        );
        let mut existed = true;
        let raw = match fs::symlink_metadata(&path) {
            Ok(meta) => {
                ensure!(meta.is_file() && meta.len() <= MAX_POLICY_BYTES, INVALID);
                let mut bytes = Vec::new();
                fs::File::open(&path)
                    .and_then(|f| f.take(MAX_POLICY_BYTES + 1).read_to_end(&mut bytes))
                    .map_err(|_| anyhow::anyhow!(INVALID))?;
                ensure!(bytes.len() as u64 <= MAX_POLICY_BYTES, INVALID);
                serde_json::from_slice::<json::Unique>(&bytes)
                    .map_err(|_| anyhow::anyhow!(INVALID))?
                    .0
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                existed = false;
                json!({"version": 1})
            }
            Err(_) => anyhow::bail!(INVALID),
        };
        Self::parse(root, raw, existed)
    }

    fn parse(root: PathBuf, raw: Value, existed: bool) -> Result<Self> {
        ensure!(raw.get("version") == Some(&json!(1)), INVALID);
        let available: BTreeSet<_> = registry::registered_source_descriptors()
            .iter()
            .filter(|d| d.capabilities.parser)
            .map(|d| d.kind)
            .collect();
        ensure!(raw.get("sources").is_none_or(Value::is_object), INVALID);
        let enabled = match raw["sources"].get("enabled") {
            None => available,
            Some(value) => {
                let ids = value.as_array().ok_or_else(|| anyhow::anyhow!(INVALID))?;
                ensure!(ids.len() <= available.len(), INVALID);
                let mut picked = BTreeSet::new();
                for id in ids {
                    let source = available
                        .iter()
                        .find(|s| Some(s.as_str()) == id.as_str())
                        .ok_or_else(|| anyhow::anyhow!(INVALID))?;
                    ensure!(picked.insert(*source), INVALID);
                }
                picked
            }
        };
        for name in ["sync", "ssh", "quota"] {
            ensure!(raw.get(name).is_none_or(Value::is_object), INVALID);
        }
        let location_map = raw["sources"]
            .get("paths")
            .cloned()
            .unwrap_or_else(|| json!({}));
        let locations =
            serde_json::from_value(location_map).map_err(|_| anyhow::anyhow!(INVALID))?;
        location::validate_locations(&locations)?;
        validate_number(&raw["sync"], "recent_days", 1, MAX_RECENT_DAYS)?;
        validate_number(&raw["sync"], "parallelism", 1, MAX_SYNC_PARALLELISM as u32)?;
        validate_number(
            &raw["quota"],
            "ttl_seconds",
            MIN_QUOTA_TTL_SECONDS,
            MAX_QUOTA_TTL_SECONDS,
        )?;
        if let Some(providers) = raw["quota"].get("providers") {
            let entries = providers
                .as_object()
                .ok_or_else(|| anyhow::anyhow!(INVALID))?;
            for (id, enabled) in entries {
                ensure!(
                    PROVIDERS.contains(&id.as_str()) && enabled.is_boolean(),
                    INVALID
                );
            }
        }
        if let Some(revisions) = raw["quota"].get("revisions") {
            let entries = revisions
                .as_object()
                .ok_or_else(|| anyhow::anyhow!(INVALID))?;
            for (id, revision) in entries {
                ensure!(
                    PROVIDERS.contains(&id.as_str()) && revision.is_u64(),
                    INVALID
                );
            }
        }
        if let Some(hosts) = raw["ssh"].get("hosts") {
            let entries = hosts.as_object().ok_or_else(|| anyhow::anyhow!(INVALID))?;
            for (id, record) in entries {
                ensure!(
                    !id.is_empty()
                        && id != "local"
                        && record["enabled"].is_boolean()
                        && record["identity"].as_str().is_some_and(|s| s.len() == 64
                            && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))),
                    INVALID
                );
            }
        }
        Ok(Self {
            root,
            raw,
            existed,
            admitted_hosts: None,
            enabled,
            locations,
        })
    }

    /// The first read limits the job to registrations already allowed at
    /// admission. The engine checks each current registration again under
    /// the worker lock, including when the document has no SSH map.
    pub(crate) fn admitted(paths: &AppPaths) -> Result<Self> {
        Self::load(paths)?
            .with_registered_hosts(paths)
            .map(|(policy, _)| policy)
    }

    pub(crate) fn with_registered_hosts(self, paths: &AppPaths) -> Result<(Self, Vec<Host>)> {
        ensure!(self.belongs_to(paths), INVALID);
        let hosts = crate::store::HostStore::registered_before_sync(&paths.db_path)
            .map_err(|_| anyhow::anyhow!(INVALID))?;
        Ok(self.with_host_snapshot(hosts))
    }

    /// 空快照明确禁止远端；不能退回到未配置时允许所有已登记主机的规则。
    pub(crate) fn with_host_snapshot(mut self, mut hosts: Vec<Host>) -> (Self, Vec<Host>) {
        hosts.retain(|host| self.host_enabled(host));
        self.admitted_hosts = Some(hosts.iter().map(host_identity).collect());
        (self, hosts)
    }

    pub(crate) fn belongs_to(&self, paths: &AppPaths) -> bool {
        self.root == paths.root_dir
    }

    pub fn enabled_sources(&self) -> &BTreeSet<SourceKind> {
        &self.enabled
    }

    pub(crate) fn explicit_sources(&self) -> bool {
        self.raw["sources"].get("enabled").is_some()
    }

    pub fn effective_location(&self, source: SourceKind) -> Option<SourceLocation> {
        environment_location(source).or_else(|| self.location(source).cloned())
    }

    pub(crate) fn effective_locations(&self) -> BTreeMap<SourceKind, SourceLocation> {
        registry::registered_source_descriptors()
            .iter()
            .filter(|d| d.capabilities.parser)
            .filter_map(|d| self.effective_location(d.kind).map(|value| (d.kind, value)))
            .collect()
    }

    pub fn location(&self, source: SourceKind) -> Option<&SourceLocation> {
        self.locations.get(&path_owner(source))
    }

    pub fn recent_days(&self) -> Option<u32> {
        self.raw["sync"]["recent_days"].as_u64().map(|n| n as u32)
    }

    pub fn parallelism(&self) -> Option<usize> {
        self.raw["sync"]["parallelism"].as_u64().map(|n| n as usize)
    }

    pub fn quota_ttl_seconds(&self) -> u32 {
        self.raw["quota"]["ttl_seconds"]
            .as_u64()
            .map_or(DEFAULT_QUOTA_TTL_SECONDS, |n| n as u32)
    }

    pub(crate) fn quota_revision(&self, id: &str) -> u64 {
        self.raw["quota"]["revisions"][id].as_u64().unwrap_or(0)
    }

    pub fn quota_enabled(&self, id: &str) -> bool {
        PROVIDERS.contains(&id) && self.raw["quota"]["providers"][id].as_bool().unwrap_or(true)
    }

    pub(crate) fn has_host_map(&self) -> bool {
        self.raw["ssh"].get("hosts").is_some()
    }

    /// Legacy profiles contact all registered SSH hosts. An explicit map
    /// requires a matching registration and opt-in, even after a label is reused.
    pub fn host_enabled(&self, host: &Host) -> bool {
        if host.transport != "ssh" || host.host_id == "local" || host.ssh_target.is_none() {
            return false;
        }
        if self
            .admitted_hosts
            .as_ref()
            .is_some_and(|set| !set.contains(&host_identity(host)))
        {
            return false;
        }
        let Some(hosts) = self.raw["ssh"].get("hosts") else {
            return true;
        };
        let entry = &hosts[&host.host_id];
        entry["enabled"] == true && entry["identity"] == host_identity(host)
    }
}

fn validate_number(section: &Value, key: &str, min: u32, max: u32) -> Result<()> {
    if let Some(value) = section.get(key) {
        ensure!(
            value
                .as_u64()
                .is_some_and(|n| (u64::from(min)..=u64::from(max)).contains(&n)),
            INVALID
        );
    }
    Ok(())
}

/// The target and command stay in SQLite. A policy never grants access to a
/// different registration accidentally bearing the same host ID.
pub fn host_identity(host: &Host) -> String {
    crate::util::hash_string(
        &json!([
            host.host_id,
            host.label,
            host.transport,
            host.ssh_target,
            host.command,
            host.added_at
        ])
        .to_string(),
    )
}

impl SharedPolicy {
    /// Per-invocation overrides never change the saved document. A repair
    /// command remains unbounded unless given its own explicit lookback.
    pub fn resolve(
        &self,
        input: &crate::sync::SyncRunOptions,
    ) -> Result<crate::sync::SyncRunOptions> {
        let mut result = input.clone();
        if !input.rebuild {
            result.recent_days = input.recent_days.or_else(|| self.recent_days());
        }
        result.parallelism = input.parallelism.or_else(|| self.parallelism());
        result.validate()?;
        Ok(result)
    }
}
