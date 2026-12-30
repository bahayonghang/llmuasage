//! Host registry for local and remote import targets.
//!
//! C1 creates the table and the local row. Remote registration and SSH
//! transport live in later tasks; this module still exposes the write APIs
//! those tasks will call so Store does not grow a second host façade.

use rusqlite::{OptionalExtension, params};

use super::Store;
use crate::error::{LlmusageError, Result};
use crate::runtime::policy::{SharedPolicy, host_identity};
use crate::util::now_utc;

/// Stable host_id written by v23 for this machine's own usage rows.
pub const LOCAL_HOST_ID: &str = "local";

// A legacy v25 failed attempt can look like a successful contact. Apply
// the same evidence check to listings, job snapshots and label lookups.
const HOST_SELECT: &str = r#"
    SELECT host_id, label, transport, ssh_target, command, added_at,
        CASE WHEN coalesce(last_error, '') = '' OR EXISTS (
            SELECT 1 FROM meta WHERE key = 'ssh_success.' || host_id AND value = last_contacted_at
        ) THEN last_contacted_at END, last_error, import_watermark
    FROM host"#;

/// One row from the `host` table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    /// Internal stable identifier; also used as the event_key prefix.
    pub host_id: String,
    /// User-visible name used by `--host` and status output.
    pub label: String,
    /// `local` or `ssh`.
    pub transport: String,
    /// SSH target for `transport='ssh'` rows.
    pub ssh_target: Option<String>,
    /// Remote command invoked over SSH. Defaults to `llmusage`.
    pub command: String,
    /// RFC 3339 timestamp when the row was inserted.
    pub added_at: String,
    /// RFC 3339 timestamp of the last successful contact, if any.
    pub last_contacted_at: Option<String>,
    /// Last import/contact error. Empty/NULL means the last contact succeeded.
    pub last_error: Option<String>,
    /// Local incremental import watermark (`event_at` of the last committed trailer).
    pub import_watermark: Option<String>,
}

/// Borrowed view onto the `host` surface of [`Store`].
pub struct HostStore<'a> {
    store: &'a Store,
}

impl<'a> HostStore<'a> {
    pub(super) fn new(store: &'a Store) -> Self {
        Self { store }
    }

    /// Returns every registered host, ordered by label.
    pub fn list(&self) -> Result<Vec<Host>> {
        let conn = self.store.open_connection()?;
        Self::list_in(&conn)
    }

    /// Snapshot registrations without initializing or migrating an empty
    /// profile on the thread submitting a job.
    pub(crate) fn registered_before_sync(path: &std::path::Path) -> Result<Vec<Host>> {
        Self::read_registrations(path, false)
    }

    /// None 表示数据库正忙，不等上一轮写入结束，也不把争用当作空登记表。
    pub(crate) fn try_registered_before_sync(path: &std::path::Path) -> Result<Option<Vec<Host>>> {
        match Self::read_registrations(path, true) {
            Err(error) if super::lock::sqlite_lock_contention(&error) => Ok(None),
            result => result.map(Some),
        }
    }

    fn read_registrations(path: &std::path::Path, no_wait: bool) -> Result<Vec<Host>> {
        if !path.try_exists()? {
            return Ok(Vec::new());
        }
        let conn = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        if no_wait {
            conn.busy_timeout(std::time::Duration::ZERO)?;
        }
        let has_hosts: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type = 'table' AND name = 'host')",
            [],
            |row| row.get(0),
        )?;
        if !has_hosts {
            return Ok(Vec::new());
        }
        Self::list_in(&conn)
    }

    fn list_in(conn: &rusqlite::Connection) -> Result<Vec<Host>> {
        let mut stmt = conn.prepare(&format!("{HOST_SELECT} ORDER BY label ASC"))?;
        let rows = stmt.query_map([], map_host_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Looks up one host by its user-visible label.
    pub fn get_by_label(&self, label: &str) -> Result<Option<Host>> {
        let conn = self.store.open_connection()?;
        let row = conn
            .query_row(
                &format!("{HOST_SELECT} WHERE label = ?1"),
                [label],
                map_host_row,
            )
            .optional()?;
        Ok(row)
    }

    /// Ignore retries for an active SSH destination from an older registration
    /// (a different insertion time), including its progress and errors. Replacing
    /// an empty destination or re-registering a retired one starts a new
    /// identity without inheriting the caller's contact status or watermark.
    /// Read back the stored host before granting access or importing shards.
    pub fn upsert(&self, host: &Host) -> Result<()> {
        self.store.write_transaction(|tx| {
            let mut host = host.clone();
            match prepare_destination(tx, &host)? {
                Registration::Current(added_at)
                    if host.transport == "ssh" && host.added_at != added_at =>
                {
                    return Ok(());
                }
                Registration::Current(added_at) => host.added_at = added_at,
                Registration::Empty(None) => {}
                Registration::Empty(Some(previous)) | Registration::Restored(previous) => {
                    host.added_at = next_registration_time(&previous);
                    host.last_contacted_at = None;
                    host.last_error = None;
                    host.import_watermark = None;
                }
            }
            tx.execute(
                r#"
                INSERT INTO host(
                    host_id, label, transport, ssh_target, command, added_at,
                    last_contacted_at, last_error, import_watermark
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                ON CONFLICT(host_id) DO UPDATE SET
                    label = excluded.label,
                    transport = excluded.transport,
                    ssh_target = excluded.ssh_target,
                    command = excluded.command,
                    added_at = excluded.added_at,
                    last_contacted_at = excluded.last_contacted_at,
                    last_error = excluded.last_error,
                    import_watermark = excluded.import_watermark
                "#,
                params![
                    host.host_id,
                    host.label,
                    host.transport,
                    host.ssh_target,
                    host.command,
                    host.added_at,
                    host.last_contacted_at,
                    host.last_error,
                    host.import_watermark,
                ],
            )?;
            Ok(())
        })?;
        Ok(())
    }

    /// Early feedback before connecting. The authoritative check is under
    /// the write fence in `prepare_destination`.
    pub(crate) fn check_history(&self, host: &Host) -> Result<()> {
        validate_destination(&self.store.open_connection()?, host).map(|_| ())
    }

    /// Insert only. Policy failure aborts the insert, and a failed DB commit
    /// leaves only a grant for an identity absent from the registry.
    pub(crate) fn register_ssh(
        &self,
        host: &Host,
        publish: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        self.store.write_transaction(|tx| {
            prepare_destination(tx, host)?;
            tx.execute(
                "INSERT INTO host(host_id, label, transport, ssh_target, command, added_at)
                 VALUES (?1, ?2, 'ssh', ?3, ?4, ?5)",
                params![
                    host.host_id,
                    host.label,
                    host.ssh_target,
                    host.command,
                    host.added_at
                ],
            )?;
            publish()
        })
    }

    /// Validate the worker generation and read the current watermark before
    /// opening the transport. Never keep a SQL transaction open over SSH.
    pub(crate) fn current_ssh(&self, selected: &Host) -> Result<Host> {
        self.store.write_transaction(|tx| {
            matching_registration(&Self::list_in(tx)?, selected)
                .cloned()
                .ok_or_else(Self::registration_changed)
        })
    }

    pub(crate) fn registration_changed() -> LlmusageError {
        LlmusageError::ConfigInvalid {
            detail: "Host registration changed. Check the label and retry.".into(),
        }
    }

    /// Deletes an SSH host row. Usage rows for that host are left in place.
    pub fn remove(&self, host_id: &str) -> Result<()> {
        let Some(host) = self.list()?.into_iter().find(|h| h.host_id == host_id) else {
            return Ok(());
        };
        // Bind the requested identity before waiting, but let the active
        // worker finish publishing policy before we acquire its writer lock.
        let operation = self.store.write_operation(super::HolderKind::Library)?;
        let policy = SharedPolicy::try_load(&operation.store.paths).map_err(policy_error)?;
        operation
            .store
            .hosts()
            .retire_ssh(&host, &policy, false)?
            .then_some(())
            .ok_or_else(Self::registration_changed)
    }

    /// A changed registration returns false without mutating either store.
    pub(crate) fn retire_ssh(
        &self,
        selected: &Host,
        policy: &SharedPolicy,
        delete_usage: bool,
    ) -> Result<bool> {
        let host_id = &selected.host_id;
        if host_id == LOCAL_HOST_ID || selected.transport != "ssh" {
            return Err(LlmusageError::ConfigInvalid {
                detail: "cannot remove the local host".into(),
            });
        }
        let writer = policy.try_host_writer()?;
        self.store.write_transaction(|tx| {
            let hosts = Self::list_in(tx)?;
            if matching_registration(&hosts, selected).is_none() {
                return Ok(false);
            }
            if delete_usage {
                for source in crate::domain::source_descriptor::registered_source_descriptors() {
                    super::schema::reset_for_source_tx(tx, source.kind, host_id)?;
                }
                clear_accounting(tx, host_id)?;
            }
            if has_history(tx, host_id)? {
                super::schema::write_meta_value(tx, &retired_key(host_id), &destination(selected))?;
            } else {
                tx.execute("DELETE FROM meta WHERE key = ?1", [retired_key(host_id)])?;
            }
            // Even an empty registration can still be referenced by a
            // queued job or an old policy. Keep no destination in this marker.
            super::schema::write_meta_value(tx, &retired_time_key(host_id), &selected.added_at)?;
            tx.execute("DELETE FROM meta WHERE key = ?1", [success_key(host_id)])?;
            tx.execute("DELETE FROM host WHERE host_id = ?1", [host_id])?;
            writer
                .publish_host(&hosts, selected, None)
                .map_err(policy_error)?;
            Ok(true)
        })
    }

    /// Persists the local import watermark for one host.
    pub fn set_watermark(&self, host_id: &str, watermark: Option<&str>) -> Result<()> {
        self.store.write_transaction(|tx| {
            tx.execute(
                "UPDATE host SET import_watermark = ?2 WHERE host_id = ?1",
                params![host_id, watermark],
            )?;
            Ok(())
        })?;
        Ok(())
    }

    /// An error records a failed attempt without advancing the last success.
    pub fn record_contact(&self, host_id: &str, last_error: Option<&str>) -> Result<()> {
        let contacted_at = now_utc();
        self.store.write_transaction(|tx| {
            // Older v25 writers stamped failed attempts as contacts. Certify
            // only our own successes or a previously error-free legacy row.
            if last_error.is_none() {
                super::schema::write_meta_value(tx, &success_key(host_id), &contacted_at)?;
            } else {
                tx.execute(
                    "INSERT OR REPLACE INTO meta(key,value)
                    SELECT ?1, last_contacted_at FROM host WHERE host_id = ?2
                    AND last_contacted_at IS NOT NULL AND coalesce(last_error,'') = ''",
                    params![success_key(host_id), host_id],
                )?;
            }
            tx.execute(
                r#"
                UPDATE host
                SET last_contacted_at = CASE WHEN ?3 IS NULL THEN ?2 ELSE last_contacted_at END,
                    last_error = ?3
                WHERE host_id = ?1
                "#,
                params![host_id, contacted_at, last_error],
            )?;
            Ok(())
        })?;
        Ok(())
    }
}

fn matching_registration<'a>(hosts: &'a [Host], selected: &Host) -> Option<&'a Host> {
    let identity = host_identity(selected);
    hosts.iter().find(|host| {
        host.host_id == selected.host_id
            && host.host_id != LOCAL_HOST_ID
            && host.transport == "ssh"
            && host_identity(host) == identity
    })
}

fn has_history(conn: &rusqlite::Connection, host_id: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM usage_event WHERE host_id = ?1)
            OR EXISTS(SELECT 1 FROM usage_bucket_30m WHERE host_id = ?1)
            OR EXISTS(SELECT 1 FROM usage_turn WHERE host_id = ?1)
            OR EXISTS(SELECT 1 FROM usage_tool_call WHERE host_id = ?1)
            OR EXISTS(SELECT 1 FROM source_file WHERE host_id = ?1)
            OR EXISTS(SELECT 1 FROM source_cursor WHERE host_id = ?1)
            OR EXISTS(SELECT 1 FROM source_sync_status WHERE host_id = ?1)",
        [host_id],
        |row| row.get(0),
    )?)
}

enum Registration {
    /// Keep the live registration's timestamp.
    Current(String),
    /// No ledger. Only a first insert lacks a previous registration time.
    Empty(Option<String>),
    /// Owned history survives, but the registration does not.
    Restored(String),
}

fn next_registration_time(previous: &str) -> String {
    let now = chrono::Utc::now();
    let next = previous
        .parse::<chrono::DateTime<chrono::Utc>>()
        .ok()
        .and_then(|time| time.checked_add_signed(chrono::Duration::nanoseconds(1)))
        .map_or(now, |time| time.max(now));
    next.to_rfc3339_opts(chrono::SecondsFormat::Nanos, true)
}

/// An active registration takes precedence over any proof left by older
/// clients. A proof for retired data is valid only until the next registration.
fn validate_destination(conn: &rusqlite::Connection, host: &Host) -> Result<Registration> {
    let active = HostStore::list_in(conn)?
        .into_iter()
        .find(|h| h.host_id == host.host_id);
    if host.host_id == LOCAL_HOST_ID {
        if host.transport != "local" || host.ssh_target.is_some() {
            return Err(LlmusageError::ConfigInvalid {
                detail: "cannot replace the local host".into(),
            });
        }
        return Ok(Registration::Current(
            active.map_or_else(|| host.added_at.clone(), |h| h.added_at),
        ));
    }
    if let Some(current) = &active
        && current.transport == host.transport
        && destination(current) == destination(host)
    {
        return Ok(Registration::Current(current.added_at.clone()));
    }
    let retired = super::schema::read_meta_value(conn, &retired_key(&host.host_id))?;
    let previous = match &active {
        Some(h) => Some(h.added_at.clone()),
        None => super::schema::read_meta_value(conn, &retired_time_key(&host.host_id))?,
    };
    if !has_history(conn, &host.host_id)? {
        // Older versions kept only a digest for a retired destination.
        return Ok(Registration::Empty(
            previous.or_else(|| retired.map(|_| host.added_at.clone())),
        ));
    }
    if active.is_none() && host.transport == "ssh" && retired == Some(destination(host)) {
        return Ok(Registration::Restored(
            previous.unwrap_or_else(|| host.added_at.clone()),
        ));
    }
    Err(LlmusageError::ConfigInvalid {
        detail: "This label has retained history. Use a new label for a different destination."
            .into(),
    })
}

fn prepare_destination(tx: &rusqlite::Transaction<'_>, host: &Host) -> Result<Registration> {
    let registration = validate_destination(tx, host)?;
    if matches!(registration, Registration::Empty(_)) {
        // Older destructive removals could leave certificates without facts.
        // Those cannot vouch for the new destination's first partial import.
        clear_accounting(tx, &host.host_id)?;
    }
    if !matches!(registration, Registration::Current(_)) {
        tx.execute(
            "DELETE FROM meta WHERE key = ?1",
            [success_key(&host.host_id)],
        )?;
    }
    tx.execute(
        "DELETE FROM meta WHERE key IN (?1, ?2)",
        [retired_key(&host.host_id), retired_time_key(&host.host_id)],
    )?;
    Ok(registration)
}

fn clear_accounting(tx: &rusqlite::Transaction<'_>, host_id: &str) -> Result<()> {
    for source in crate::domain::source_descriptor::registered_source_descriptors() {
        tx.execute(
            "DELETE FROM meta WHERE key = ?1",
            [super::schema::token_accounting_key_for_host(
                host_id,
                source.kind,
            )],
        )?;
    }
    tx.execute(
        "DELETE FROM meta WHERE key = ?1",
        [super::schema::omp_split_migrated_key(host_id)],
    )?;
    Ok(())
}

fn policy_error(error: anyhow::Error) -> LlmusageError {
    LlmusageError::ConfigInvalid {
        detail: error.to_string(),
    }
}

fn success_key(id: &str) -> String {
    format!("ssh_success.{id}")
}

fn retired_time_key(id: &str) -> String {
    format!("retired_ssh_added_at.{id}")
}

fn retired_key(id: &str) -> String {
    format!("retired_ssh_destination.{id}")
}

fn destination(host: &Host) -> String {
    crate::util::hash_string(
        &serde_json::json!([host.label, host.ssh_target, host.command]).to_string(),
    )
}

fn map_host_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Host> {
    Ok(Host {
        host_id: row.get(0)?,
        label: row.get(1)?,
        transport: row.get(2)?,
        ssh_target: row.get(3)?,
        command: row.get(4)?,
        added_at: row.get(5)?,
        last_contacted_at: row.get(6)?,
        last_error: row.get(7)?,
        import_watermark: row.get(8)?,
    })
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;
    use crate::paths::AppPaths;
    use crate::store::Store;

    #[test]
    fn bootstrap_seeds_local_host_and_host_store_round_trips() -> anyhow::Result<()> {
        let temp = TempDir::new()?;
        let paths = AppPaths::with_root(temp.path().to_path_buf())?;
        let store = Store::new(&paths)?;
        store.bootstrap()?;

        let listed = store.hosts().list()?;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].host_id, LOCAL_HOST_ID);
        assert_eq!(listed[0].label, LOCAL_HOST_ID);
        assert_eq!(listed[0].transport, "local");
        assert_eq!(listed[0].command, "llmusage");

        let local = store.hosts().get_by_label(LOCAL_HOST_ID)?;
        assert_eq!(
            local.as_ref().map(|host| host.host_id.as_str()),
            Some(LOCAL_HOST_ID)
        );

        store.hosts().upsert(&Host {
            host_id: "devbox".to_string(),
            label: "devbox".to_string(),
            transport: "ssh".to_string(),
            ssh_target: Some("me@devbox".to_string()),
            command: "llmusage".to_string(),
            added_at: "2026-08-20T00:00:00Z".to_string(),
            last_contacted_at: None,
            last_error: None,
            import_watermark: None,
        })?;
        store
            .hosts()
            .record_contact("devbox", Some("ssh timed out"))?;
        store
            .hosts()
            .set_watermark("devbox", Some("2026-08-20T01:00:00Z"))?;

        let remote = store.hosts().get_by_label("devbox")?.expect("devbox row");
        assert_eq!(remote.transport, "ssh");
        assert_eq!(remote.last_error.as_deref(), Some("ssh timed out"));
        assert_eq!(
            remote.import_watermark.as_deref(),
            Some("2026-08-20T01:00:00Z")
        );
        assert!(remote.last_contacted_at.is_none());
        store.hosts().record_contact("devbox", None)?;
        let success = store.hosts().get_by_label("devbox")?.unwrap();
        assert!(success.last_contacted_at.is_some());
        assert!(success.last_error.is_none());
        store.hosts().record_contact("devbox", Some("offline"))?;
        assert_eq!(
            store
                .hosts()
                .get_by_label("devbox")?
                .unwrap()
                .last_contacted_at,
            success.last_contacted_at
        );

        store.hosts().remove("devbox")?;
        assert!(store.hosts().get_by_label("devbox")?.is_none());
        assert_eq!(store.hosts().list()?.len(), 1);
        Ok(())
    }
}
