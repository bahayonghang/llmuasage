//! Full local replay. Ordinary sync continues to commit individual changed sessions.
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::io::Read;

use super::*;
use crate::store::LOCAL_HOST_ID;

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct GrokInputs {
    pub root_missing: bool,
    pub discovered: usize,
    pub missing: usize,
    pub outside: usize,
    pub uncovered_sessions: usize,
    pub inaccessible: bool,
}

impl GrokInputs {
    pub(crate) fn inspect(
        store: &Store,
        listing: &source_files::SourceFileListing,
        history_paths: &HashSet<String>,
    ) -> Result<Self> {
        let paths: HashSet<_> = listing.paths.iter().collect();
        let covered: HashSet<_> = paths
            .iter()
            .filter_map(|p| p.parent())
            .map(|p| hash_string(&p.to_string_lossy()))
            .collect();
        let mut inputs = Self {
            root_missing: matches!(std::fs::metadata(&listing.root), Err(err) if err.kind() == std::io::ErrorKind::NotFound),
            discovered: paths.len(),
            uncovered_sessions: history_paths.difference(&covered).count(),
            inaccessible: !listing.errors.is_empty()
                || listing.paths.iter().any(|path| File::open(path).is_err()),
            ..Default::default()
        };
        let mut tracked: HashSet<_> = store
            .source_files()
            .tracked_paths(SourceKind::Grok, LOCAL_HOST_ID)?
            .into_iter()
            .collect();
        tracked.extend(
            store
                .cursors()
                .load_file_cursors(SourceKind::Grok, LOCAL_HOST_ID)?
                .into_keys(),
        );
        for raw in tracked {
            let path = PathBuf::from(raw);
            if !paths.contains(&path) {
                match std::fs::metadata(path) {
                    Ok(metadata) if metadata.is_file() => inputs.outside += 1,
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => inputs.missing += 1,
                    _ => inputs.inaccessible = true,
                }
            }
        }
        Ok(inputs)
    }

    pub(crate) fn has_loss(&self) -> bool {
        self.missing + self.outside + self.uncovered_sessions > 0
    }

    pub(crate) fn validate(&self, allow_loss: bool) -> Result<()> {
        let kind = crate::sync::failure::FailureKind::GrokCoverage {
            inputs: self.clone(),
        };
        if self.inaccessible || (!allow_loss && self.has_loss()) {
            return Err(crate::sync::failure::SyncFailure::new(kind, format!(
                "Refusing lossy sync --rebuild for Grok: root_missing={}, discovered={}, missing={}, outside={}, uncovered_sessions={}, inaccessible={}. Restore ~/.grok/sessions or correct GROK_HOME and retry. Explicit --allow-lossy-rebuild accepts missing or out-of-coverage history only.",
                self.root_missing, self.discovered, self.missing, self.outside, self.uncovered_sessions, self.inaccessible
            )).into());
        }
        Ok(())
    }
}

pub(crate) fn inspect_inputs(store: &Store) -> Result<GrokInputs> {
    GrokInputs::inspect(
        store,
        &source_files::list_grok_session_files(),
        &store.grok_history_paths()?,
    )
}

pub(crate) async fn run(
    store: &Store,
    writer: &mut SyncRunWriter,
    allow_loss: bool,
    cancel: &CancellationToken,
    mut progress: Option<ProgressSink<'_>>,
) -> Result<SourceSyncStats> {
    let started = Instant::now();
    let listing = source_files::list_grok_session_files();
    if let Some(error) = listing.error_summary_with_feedback(SourceKind::Grok) {
        anyhow::bail!("Grok discovery incomplete: {error}");
    }
    let history_paths = store.grok_history_paths()?;
    GrokInputs::inspect(store, &listing, &history_paths)?.validate(allow_loss)?;
    let mut fingerprints = BTreeMap::new();
    for path in &listing.paths {
        let file = File::open(path).with_context(|| {
            format!("Grok input unreadable: {}; restore access", path.display())
        })?;
        let mut digest = Sha256::new();
        let reader = DigestReader {
            file,
            digest: &mut digest,
        };
        validate_file(reader, path, cancel).map_err(|error| {
            anyhow::anyhow!(
                "Grok input failed validation ({}): {error:#}; restore the complete original file",
                path.display()
            )
        })?;
        fingerprints.insert(path.clone(), <[u8; 32]>::from(digest.finalize()));
    }
    let fingerprints = std::sync::Arc::new(fingerprints);
    let file_count = listing.paths.len();
    emit_progress(
        &mut progress,
        SyncEvent::SourceStarted {
            source: SourceKind::Grok,
            files_total: file_count as u64,
        },
    );
    let mut sessions = BTreeMap::<PathBuf, Vec<PathBuf>>::new();
    for path in listing.paths {
        sessions
            .entry(path.parent().unwrap().to_path_buf())
            .or_default()
            .push(path);
    }
    let legacy = store.has_legacy_token_accounting(SourceKind::Grok)?;
    let mut missing_inputs = HashSet::new();
    if allow_loss {
        let paths = store
            .source_files()
            .tracked_paths(SourceKind::Grok, LOCAL_HOST_ID)?;
        let cursors = store
            .cursors()
            .load_file_cursors(SourceKind::Grok, LOCAL_HOST_ID)?;
        for raw in paths.into_iter().chain(cursors.into_keys()) {
            let path = PathBuf::from(raw);
            if !fingerprints.contains_key(&path) {
                missing_inputs.insert(path);
            }
        }
    }
    let mut shard = SyncShard::new(SourceKind::Grok);
    let (_, counter) = FileProgress::new();
    let mut bytes_scanned = 0;
    for (session_dir, files) in sessions {
        let task_cancel = cancel.clone();
        let counter = counter.clone();
        let path_hash = hash_string(&session_dir.to_string_lossy());
        let had_usage = history_paths.contains(&path_hash);
        let mut previous = if had_usage {
            store.source_files().grok_session_usage(&path_hash)?
        } else {
            Vec::new()
        };
        if !missing_inputs.is_empty() {
            let prefix = format!(
                "grok:{}:",
                session_dir.file_name().unwrap().to_string_lossy()
            );
            previous.retain(|turn| {
                let sidecar = turn
                    .key
                    .strip_prefix(&prefix)
                    .and_then(ledger::origin_sidecar);
                !sidecar.is_some_and(|name| missing_inputs.contains(&session_dir.join(name)))
            });
        }
        let plan = GrokSessionPlan {
            verify_context: ledger::has_context_history(&session_dir, &previous),
            session_dir,
            files,
            had_history: had_usage,
            verify_legacy_keys: legacy && had_usage,
            verified_inputs: Some(fingerprints.clone()),
        };
        let output = task::spawn_blocking(move || parse_grok_session(plan, counter, task_cancel))
            .await?
            .context("Could not read Grok inputs; restore access before rebuilding")?;
        ensure!(
            !output.cancelled && !cancel.is_cancelled(),
            "Grok rebuild cancelled"
        );
        if let Some(issues) = output.parse_issues.summary_text() {
            anyhow::bail!(
                "Grok input failed validation ({issues}); restore the original file before rebuilding"
            );
        }
        ensure!(
            output.cursors.iter().all(|c| c.offset == c.file_size),
            "Grok input has an incomplete record; retry after the file is complete"
        );
        if !previous.is_empty() {
            ensure!(
                (!output.events.is_empty() || output.attributed_to_parent)
                    && ledger::covers_history(&output, &previous, ledger::Replay::Rebuild),
                "Grok input no longer covers stored turns; restore the complete session before rebuilding"
            );
        }
        bytes_scanned += output.bytes_scanned;
        shard.events.extend(output.events);
        shard.cursors.extend(output.cursors);
        shard.seen_file_paths.extend(output.seen_file_paths);
    }
    ensure!(!cancel.is_cancelled(), "Grok rebuild cancelled");
    let current = source_files::list_grok_session_files();
    ensure!(
        current.root == listing.root
            && current.errors.is_empty()
            && current.paths.iter().eq(fingerprints.keys()),
        "Grok inputs changed during replay; retry when the session files are stable"
    );
    for (path, original) in fingerprints.iter() {
        ensure!(
            fingerprint(path, cancel)? == *original,
            "Grok input changed during replay: {}; retry after the session finishes",
            path.display()
        );
    }
    let events_seen = shard.events.len();
    let parse_ms = started.elapsed().as_millis() as u64;
    let committed = writer.commit_grok_rebuild(shard, cancel)?;
    Ok(SourceSyncStats {
        source: SourceKind::Grok,
        files_processed: file_count,
        changed_files: file_count,
        bytes_scanned,
        events_seen,
        events_replayed: events_seen,
        events_inserted: committed.events_inserted,
        inserted_usage: committed.inserted_usage,
        parse_ms,
        write_ms: committed.write_ms,
        ..Default::default()
    })
}

/// Check the bytes actually consumed by the parser. A transient replacement
/// restored before the final inventory check must not publish a different replay.
pub(super) struct ReplayFile {
    file: File,
    check: Option<(Sha256, [u8; 32])>,
}

impl ReplayFile {
    pub(super) fn open(path: &Path, expected: Option<&[u8; 32]>) -> std::io::Result<Self> {
        Ok(Self {
            file: File::open(path)?,
            check: expected.map(|value| (Sha256::new(), *value)),
        })
    }
}

impl Read for ReplayFile {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.file.read(buf)?;
        if let Some((digest, expected)) = &mut self.check {
            digest.update(&buf[..n]);
            if n == 0 && !buf.is_empty() && <[u8; 32]>::from(digest.clone().finalize()) != *expected
            {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "Grok input changed during replay",
                ));
            }
        }
        Ok(n)
    }
}

// Bind the digest to the bytes that passed structural validation. Reading remains
// bounded even for large event streams or an oversized sidecar.
struct DigestReader<'a> {
    file: File,
    digest: &'a mut Sha256,
}

impl Read for DigestReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.file.read(buf)?;
        self.digest.update(&buf[..n]);
        Ok(n)
    }
}

fn validate_file(reader: DigestReader<'_>, path: &Path, cancel: &CancellationToken) -> Result<()> {
    if path.extension().is_some_and(|ext| ext == "jsonl") {
        let mut records = BoundedJsonlReader::from_read(reader);
        let mut issues = ParseIssues::default();
        let status =
            records.read_json_records(SourceKind::Grok, "", cancel, &mut issues, |record| {
                Ok(if record.value.is_object() {
                    JsonlRecordDisposition::Ignored
                } else {
                    JsonlRecordDisposition::Malformed
                })
            })?;
        ensure!(
            status != JsonlReadStatus::Cancelled,
            "Grok rebuild cancelled"
        );
        ensure!(issues.total() == 0, "malformed or oversized JSONL record");
        ensure!(
            records.complete_offset() == records.current_offset(),
            "incomplete JSONL record"
        );
    } else {
        let mut bytes = Vec::new();
        reader
            .take(DEFAULT_MAX_JSONL_RECORD_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= DEFAULT_MAX_JSONL_RECORD_BYTES,
            "oversized JSON sidecar"
        );
        ensure!(
            serde_json::from_slice::<Value>(&bytes)?.is_object(),
            "expected a JSON object"
        );
    }
    Ok(())
}

fn fingerprint(path: &Path, cancel: &CancellationToken) -> Result<[u8; 32]> {
    let mut file = File::open(path)
        .with_context(|| format!("Grok input unreadable: {}; restore access", path.display()))?;
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 32 * 1024];
    loop {
        ensure!(!cancel.is_cancelled(), "Grok rebuild cancelled");
        let n = file
            .read(&mut buffer)
            .with_context(|| format!("Grok input read failed: {}", path.display()))?;
        if n == 0 {
            break;
        }
        digest.update(&buffer[..n]);
    }
    Ok(digest.finalize().into())
}
