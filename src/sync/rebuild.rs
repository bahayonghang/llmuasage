//! Verify the effective parser inventory before any batch reset. A path can
//! still exist on disk after it has left the selected discovery roots.
use crate::{
    SourceKind, Store,
    parsers::{opencode, source_files::*, zcode},
    store::{LOCAL_HOST_ID, LossyRebuildRisk},
};
use anyhow::Result;
use std::collections::BTreeSet;

pub(super) fn local_risk(
    store: &Store,
    source: SourceKind,
    batch: &[SourceKind],
    recent_cutoff_ms: Option<i64>,
) -> Result<LossyRebuildRisk> {
    let files = store.source_files();
    let protected = store.host_source_event_count(LOCAL_HOST_ID, source)?.max(0) as u64;
    if protected == 0 || source.is_antigravity() || source == SourceKind::Grok {
        // Grok and Antigravity have additional replay-specific validation.
        return Ok(files.lossy_rebuild_risk(source, LOCAL_HOST_ID)?);
    }
    let missing = match source {
        SourceKind::Opencode | SourceKind::Zcode => {
            let previous = files.lossy_rebuild_risk(source, LOCAL_HOST_ID)?;
            if previous.has_risk() {
                return Ok(previous);
            }
            let keys = if source == SourceKind::Opencode {
                opencode::replayable_event_keys(recent_cutoff_ms)
            } else {
                zcode::replayable_event_keys(recent_cutoff_ms)
            };
            match keys {
                Ok(keys) if files.local_event_keys_covered(source, &keys)? => 0,
                _ => 1,
            }
        }
        _ => {
            let listing = match source {
                SourceKind::Claude => list_claude_project_logs(),
                SourceKind::Codex => list_codex_session_files(),
                SourceKind::Pi => list_pi_session_files(),
                SourceKind::Omp => list_omp_session_files(),
                SourceKind::Cindy => list_cindy_session_files(),
                SourceKind::KimiCode => list_kimi_wire_files(),
                SourceKind::DeepseekHarness => list_dsh_session_files(),
                _ => unreachable!("specialized replay check"),
            };
            let mut candidates: BTreeSet<_> = listing.file_paths().into_iter().collect();
            // Pi v2 included OMP sessions. They remain replayable only if
            // this very rebuild also includes the new owner of those files.
            if source == SourceKind::Pi
                && batch.contains(&SourceKind::Omp)
                && store.has_legacy_token_accounting(SourceKind::Pi)?
            {
                candidates.extend(list_omp_session_files().file_paths());
            }
            let mut tracked: BTreeSet<_> = files
                .tracked_paths(source, LOCAL_HOST_ID)?
                .into_iter()
                .collect();
            tracked.extend(
                store
                    .cursors()
                    .load_file_cursors(source, LOCAL_HOST_ID)?
                    .into_values()
                    .map(|c| c.file_path)
                    .filter(|path| !path.is_empty()),
            );
            tracked
                .iter()
                .filter(|path| !candidates.contains(*path) || std::fs::File::open(path).is_err())
                .count() as u64
        }
    };
    Ok(LossyRebuildRisk {
        host_id: LOCAL_HOST_ID.into(),
        source,
        missing_file_count: missing,
        protected_event_count: if missing > 0 { protected } else { 0 },
    })
}
