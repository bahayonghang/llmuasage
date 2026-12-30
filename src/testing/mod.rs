//! Feature-gated test fixtures for downstream adapters.
//!
//! Enable with `features = ["testing"]` in dev-dependencies. The helpers create
//! isolated tempdir-backed stores and seed only local SQLite rows; they never
//! inspect a real user home directory.

use rusqlite::params;
use tempfile::TempDir;

use crate::{
    error::Result,
    paths::AppPaths,
    query::pricing::{self, PRICING_MIXED, PRICING_UNPRICED},
    store::{BootstrapOptions, Store},
};

thread_local! {
    pub(crate) static QUOTA_CLOCK: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Run a synchronous adapter check at a fixed quota-cache timestamp.
/// The override stays on this thread and restores the previous clock on unwind.
pub fn with_quota_clock<T>(unix_seconds: u64, check: impl FnOnce() -> T) -> T {
    struct Restore(Option<u64>);
    impl Drop for Restore {
        fn drop(&mut self) {
            QUOTA_CLOCK.set(self.0);
        }
    }
    let _restore = Restore(QUOTA_CLOCK.replace(Some(unix_seconds)));
    check()
}

#[cfg(test)]
pub(crate) fn trace_statements(
    conn: &mut rusqlite::Connection,
    callback: Option<fn(rusqlite::trace::TraceEvent<'_>)>,
) {
    use rusqlite::trace::TraceEventCodes;

    let events = if callback.is_some() {
        TraceEventCodes::SQLITE_TRACE_STMT
    } else {
        TraceEventCodes::empty()
    };
    conn.trace_v2(events, callback)
        .expect("set SQLite statement trace");
}

/// Link two test-owned directories to simulate replacement on Windows.
#[cfg(all(test, windows))]
pub(crate) fn fixture_junction(
    alias: &std::path::Path,
    target: &std::path::Path,
) -> anyhow::Result<()> {
    use anyhow::{Context, ensure};
    use std::{path::PathBuf, process::Command};

    let root = std::env::var_os("SystemRoot").context("locating Windows for fixture junction")?;
    let cmd = PathBuf::from(root).join("System32").join("cmd.exe");
    ensure!(
        cmd.is_absolute() && cmd.is_file(),
        "missing absolute system command interpreter: {}",
        cmd.display()
    );
    let result = Command::new(&cmd)
        .args(["/d", "/c", "mklink", "/J"])
        .arg(alias)
        .arg(target)
        .output()
        .with_context(|| format!("starting {} to create a fixture junction", cmd.display()))?;
    ensure!(
        result.status.success(),
        "fixture junction failed: {result:?}"
    );
    Ok(())
}

/// Isolated llmusage test runtime.
pub struct Fixture {
    _tempdir: TempDir,
    store: Store,
}

impl Fixture {
    /// Creates a tempdir-backed runtime root and bootstraps the SQLite store.
    pub fn new() -> Result<Self> {
        Self::with_bootstrap_options(BootstrapOptions::default())
    }

    /// Creates a fixture while applying bootstrap-time options such as raw
    /// archive opt-in.
    pub fn with_bootstrap_options(options: BootstrapOptions) -> Result<Self> {
        let tempdir = TempDir::new()?;
        let paths = AppPaths::with_root(tempdir.path().join(".llmusage"))?;
        let store = Store::new(&paths)?;
        store.bootstrap_with(options)?;
        Ok(Self {
            _tempdir: tempdir,
            store,
        })
    }

    /// Returns the isolated runtime paths.
    pub fn paths(&self) -> &AppPaths {
        &self.store.paths
    }

    /// Returns the bootstrapped store.
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Inserts one normalized usage event row directly into SQLite.
    pub fn seed_event(&self, event: SeedEvent<'_>) -> Result<()> {
        let conn = self.store.open_connection()?;
        conn.execute(
            r#"
            INSERT INTO usage_event(
                event_key, source, provider_label, model, event_at, hour_start,
                input_tokens, cache_read_tokens, cache_creation_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source, pricing_rate,
                project_hash, project_label, project_ref, path_hash,
                session_id, session_label, source_path_hash, created_at
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6,
                ?7, ?8, ?9,
                ?10, ?11, ?12,
                ?13, ?14, ?15, ?16, ?17,
                ?18, ?19, ?20, ?21,
                ?22, ?23, ?24, ?25
            )
            "#,
            params![
                event.event_key,
                event.source,
                event.provider_label,
                event.model,
                event.event_at,
                event.hour_start.unwrap_or(event.event_at),
                event.input_tokens,
                event.cache_read_tokens,
                event.cache_creation_tokens,
                event.output_tokens,
                event.reasoning_output_tokens,
                event.total_tokens,
                event.cost_with_cache_usd,
                event.cost_without_cache_usd,
                event.pricing_status,
                event.pricing_source,
                event.pricing_rate,
                event.project_hash,
                event.project_label,
                event.project_ref,
                event.path_hash,
                event.session_id,
                event.session_label,
                event.source_path_hash,
                event.created_at.unwrap_or(event.event_at),
            ],
        )?;
        let breakdown = if event.pricing_status == PRICING_UNPRICED
            && event.pricing_source.is_none()
            && event.pricing_rate.is_none()
            && event.cost_with_cache_usd == 0.0
            && event.cost_without_cache_usd == 0.0
        {
            pricing::compute_cost(
                event.source,
                event.model,
                pricing::CostTokens {
                    input: event.input_tokens,
                    cache_read: event.cache_read_tokens,
                    cache_creation: event.cache_creation_tokens,
                    output: event.output_tokens,
                    reasoning_output: event.reasoning_output_tokens,
                },
            )
        } else {
            pricing::CostBreakdown {
                cost_with_cache_usd: event.cost_with_cache_usd,
                cost_without_cache_usd: event.cost_without_cache_usd,
                pricing_status: parse_seed_pricing_status(event.pricing_status),
                pricing_source: event.pricing_source.map(str::to_string),
                pricing_rate: event.pricing_rate.map(str::to_string),
            }
        };
        let bucket_sql = format!(
            r#"
            INSERT INTO usage_bucket_30m(
                source, provider_label, model, hour_start, project_hash, project_label, project_ref,
                input_tokens, cache_read_tokens, cache_creation_tokens,
                output_tokens, reasoning_output_tokens, total_tokens,
                cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source, pricing_rate,
                event_count, updated_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, 1, ?19)
            ON CONFLICT(host_id, source, provider_label, model, hour_start, project_hash) DO UPDATE SET
                input_tokens = input_tokens + excluded.input_tokens,
                cache_read_tokens = cache_read_tokens + excluded.cache_read_tokens,
                cache_creation_tokens = cache_creation_tokens + excluded.cache_creation_tokens,
                output_tokens = output_tokens + excluded.output_tokens,
                reasoning_output_tokens = reasoning_output_tokens + excluded.reasoning_output_tokens,
                total_tokens = total_tokens + excluded.total_tokens,
                cost_with_cache_usd = cost_with_cache_usd + excluded.cost_with_cache_usd,
                cost_without_cache_usd = cost_without_cache_usd + excluded.cost_without_cache_usd,
                pricing_status = CASE
                    WHEN pricing_status = excluded.pricing_status THEN pricing_status
                    ELSE '{PRICING_MIXED}'
                END,
                pricing_source = CASE
                    WHEN pricing_source IS excluded.pricing_source THEN pricing_source
                    ELSE '{PRICING_MIXED}'
                END,
                pricing_rate = CASE
                    WHEN pricing_rate IS excluded.pricing_rate THEN pricing_rate
                    ELSE '{PRICING_MIXED}'
                END,
                event_count = event_count + excluded.event_count,
                updated_at = excluded.updated_at
            "#
        );
        conn.execute(
            &bucket_sql,
            params![
                event.source,
                event.provider_label,
                event.model,
                event.hour_start.unwrap_or(event.event_at),
                event.project_hash,
                event.project_label,
                event.project_ref,
                event.input_tokens,
                event.cache_read_tokens,
                event.cache_creation_tokens,
                event.output_tokens,
                event.reasoning_output_tokens,
                event.total_tokens,
                breakdown.cost_with_cache_usd,
                breakdown.cost_without_cache_usd,
                breakdown.pricing_status.as_str(),
                breakdown.pricing_source,
                breakdown.pricing_rate,
                event.created_at.unwrap_or(event.event_at),
            ],
        )?;
        Ok(())
    }

    /// Seeds a stress-scale dashboard dataset used by performance measurement
    /// and cache tests: `existing_files`/`missing_files` `source_file` rows
    /// (the former backed by real files created under the fixture root so
    /// `Path::exists` pays a real stat cost), plus `models` distinct models
    /// with `usage_bucket_30m` and `usage_turn` rows for compare queries.
    pub fn seed_stress_dashboard(
        &self,
        existing_files: usize,
        missing_files: usize,
        models: usize,
    ) -> Result<()> {
        let conn = self.store.open_connection()?;
        let files_root = self.paths().root_dir.join("stress-files");
        std::fs::create_dir_all(&files_root)?;
        let now = "2026-05-05T00:00:00Z";
        let sources = ["codex", "claude", "opencode"];

        conn.execute_batch("BEGIN")?;
        let seed_result = (|| -> Result<()> {
            for idx in 0..existing_files {
                let path = files_root.join(format!("file-{idx}.jsonl"));
                std::fs::write(&path, b"{}\n")?;
                conn.execute(
                    "INSERT OR REPLACE INTO source_file(source, file_path, state, last_seen_at, last_state_change_at) VALUES (?1, ?2, 'live', ?3, ?3)",
                    params![sources[idx % sources.len()], path.display().to_string(), now],
                )?;
            }
            for idx in 0..missing_files {
                let path = files_root.join(format!("missing-{idx}.jsonl"));
                conn.execute(
                    "INSERT OR REPLACE INTO source_file(source, file_path, state, last_seen_at, last_state_change_at) VALUES (?1, ?2, 'live', ?3, ?3)",
                    params![sources[idx % sources.len()], path.display().to_string(), now],
                )?;
            }
            for model_idx in 0..models {
                let source = sources[model_idx % sources.len()];
                let model = format!("stress-model-{model_idx:02}");
                for bucket_idx in 0..4 {
                    let hour_start = format!("2026-05-{:02}T00:00:00Z", 1 + bucket_idx);
                    conn.execute(
                        r#"
                        INSERT INTO usage_bucket_30m(
                            source, model, hour_start, project_hash, project_label, project_ref,
                            input_tokens, cache_read_tokens, cache_creation_tokens,
                            output_tokens, reasoning_output_tokens, total_tokens,
                            cost_with_cache_usd, cost_without_cache_usd, pricing_status, pricing_source,
                            event_count, updated_at
                        ) VALUES (?1, ?2, ?3, 'project-stress', 'Project Stress', NULL,
                            100, 0, 0, 50, 0, 150, 0.05, 0.05, 'static', 'static-v1',
                            6, ?4)
                        "#,
                        params![source, model, hour_start, now],
                    )?;
                }
                for turn_idx in 0..30 {
                    conn.execute(
                        r#"
                        INSERT INTO usage_turn(
                            turn_key, source, session_id, source_path_hash, project_hash,
                            primary_model, started_at, category, has_edits, retries,
                            one_shot, call_count, input_tokens, cache_read_tokens,
                            cache_creation_tokens, output_tokens, reasoning_output_tokens,
                            total_tokens, created_at
                        ) VALUES (?1, ?2, 'session-stress', 'path-stress',
                            'project-stress', ?3, '2026-05-01T00:00:00Z', 'coding',
                            ?4, 0, 1, 1, 100, 0, 0, 50, 0, 150, ?5)
                        "#,
                        params![
                            format!("turn:stress:{model_idx}:{turn_idx}"),
                            source,
                            model,
                            (turn_idx % 2) as i64,
                            now
                        ],
                    )?;
                }
            }
            Ok(())
        })();
        match seed_result {
            Ok(()) => {
                conn.execute_batch("COMMIT")?;
                Ok(())
            }
            Err(err) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(err)
            }
        }
    }

    /// Seeds dashboard-heavy tables with deterministic synthetic rows.
    pub fn seed_dashboard(&self, rows: usize) -> Result<()> {
        let conn = self.store.open_connection()?;
        conn.execute(
            "INSERT OR IGNORE INTO integration_install(source, install_type, status, config_path, backup_path, details_json, updated_at) VALUES ('codex', 'probe', 'ready', NULL, NULL, NULL, '2026-05-05T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT OR IGNORE INTO run_log(command, status, summary, error, started_at, finished_at, duration_ms) VALUES ('sync', 'aborted', NULL, 'recovered stale running record', '2026-05-05T00:00:00Z', '2026-05-05T00:01:00Z', 60000)",
            [],
        )?;
        conn.execute(
            "INSERT OR IGNORE INTO source_cursor(source, cursor_key, sqlite_status, updated_at) VALUES ('opencode', 'main', 'ok', '2026-05-05T00:00:00Z')",
            [],
        )?;

        let models = ["gpt-5", "claude-sonnet-4", "o3"];
        let sources = ["codex", "claude", "opencode"];
        for idx in 0..rows {
            let source = sources[idx % sources.len()];
            let model = models[idx % models.len()];
            let event_key = format!("{source}:fixture:{idx}");
            let project_hash = format!("project-{}-{}", idx % 4, idx / (28 * 24));
            let project_label = format!("Project {}", idx % 4);
            let project_ref = format!("ref-{}", idx % 4);
            let path_hash = format!("path-{idx}");
            let day = 1 + ((idx / 24) % 28);
            let hour = idx % 24;
            let hour_start = format!("2026-04-{day:02}T{hour:02}:00:00Z");
            let event_at = format!("2026-04-{day:02}T{hour:02}:15:00Z");
            let input_tokens = 10 + (idx % 7) as i64;
            let cache_read_tokens = (idx % 3) as i64;
            let cache_creation_tokens = (idx % 4) as i64;
            let output_tokens = 5 + (idx % 5) as i64;
            let reasoning_output_tokens = (idx % 2) as i64;
            let total_tokens = input_tokens
                + cache_read_tokens
                + cache_creation_tokens
                + output_tokens
                + reasoning_output_tokens;
            let updated_at = format!("2026-05-05T00:{:02}:00Z", idx % 60);
            let seed = SeedEvent {
                event_key: &event_key,
                source,
                model,
                event_at: &event_at,
                hour_start: Some(&hour_start),
                input_tokens,
                cache_read_tokens,
                cache_creation_tokens,
                output_tokens,
                reasoning_output_tokens,
                total_tokens,
                project_hash: &project_hash,
                project_label: &project_label,
                project_ref: Some(&project_ref),
                path_hash: &path_hash,
                created_at: Some(&updated_at),
                ..SeedEvent::default()
            };
            self.seed_event(seed)?;
        }
        Ok(())
    }
}

fn parse_seed_pricing_status(raw: &str) -> pricing::PricingStatus {
    pricing::PricingStatus::from_stored(raw)
}

/// Direct seed row accepted by [`Fixture::seed_event`].
#[derive(Debug, Clone)]
pub struct SeedEvent<'a> {
    pub event_key: &'a str,
    pub source: &'a str,
    pub provider_label: &'a str,
    pub model: &'a str,
    pub event_at: &'a str,
    pub hour_start: Option<&'a str>,
    pub input_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_creation_tokens: i64,
    pub output_tokens: i64,
    pub reasoning_output_tokens: i64,
    pub total_tokens: i64,
    pub cost_with_cache_usd: f64,
    pub cost_without_cache_usd: f64,
    pub pricing_status: &'a str,
    pub pricing_source: Option<&'a str>,
    pub pricing_rate: Option<&'a str>,
    pub project_hash: &'a str,
    pub project_label: &'a str,
    pub project_ref: Option<&'a str>,
    pub path_hash: &'a str,
    pub session_id: Option<&'a str>,
    pub session_label: Option<&'a str>,
    pub source_path_hash: Option<&'a str>,
    pub created_at: Option<&'a str>,
}

impl Default for SeedEvent<'_> {
    fn default() -> Self {
        Self {
            event_key: "test:event",
            source: "codex",
            provider_label: "",
            model: "gpt-5",
            event_at: "2026-05-08T00:00:00Z",
            hour_start: None,
            input_tokens: 1,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            output_tokens: 0,
            reasoning_output_tokens: 0,
            total_tokens: 1,
            cost_with_cache_usd: 0.0,
            cost_without_cache_usd: 0.0,
            pricing_status: PRICING_UNPRICED,
            pricing_source: None,
            pricing_rate: None,
            project_hash: "project-test",
            project_label: "Project Test",
            project_ref: None,
            path_hash: "path-test",
            session_id: None,
            session_label: None,
            source_path_hash: None,
            created_at: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{query::Dashboard, testing::SeedEvent};

    use super::Fixture;

    #[test]
    fn fixture_bootstraps_store_and_seeds_event() -> anyhow::Result<()> {
        let fixture = Fixture::new()?;
        fixture.seed_event(SeedEvent {
            event_key: "codex:test:1",
            input_tokens: 42,
            total_tokens: 42,
            ..SeedEvent::default()
        })?;

        let overview = Dashboard::open(fixture.store())?.overview(&Default::default())?;
        assert_eq!(overview.total.total_tokens, 42);
        Ok(())
    }

    #[test]
    fn seed_dashboard_populates_dashboard_snapshot() -> anyhow::Result<()> {
        let fixture = Fixture::new()?;
        fixture.seed_dashboard(12)?;

        let snapshot = Dashboard::open(fixture.store())?.snapshot(&Default::default())?;
        assert_eq!(snapshot.overview.bucket_count, 12);
        assert!(!snapshot.models.is_empty());
        Ok(())
    }
}
