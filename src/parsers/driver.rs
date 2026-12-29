use anyhow::Result;
use chrono::{DateTime, Utc};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::info;

use super::{SourceParser, SourceSyncStats, SyncEvent};
use crate::{
    domain::source_diagnostics::SourceIssues,
    models::SourceKind,
    store::{LOCAL_HOST_ID, Store, SyncRunWriter},
};

/// Drives a fixed list of [`SourceParser`] implementations against the shared
/// writer in registration order.
///
/// Sequencing is intentional: every parser shares one [`SyncRunWriter`] /
/// SQLite connection, so concurrent parsers would contend on the same write
/// path. After each parse the driver overrides `lock_wait_ms` so callers see
/// a uniform wait metric regardless of which parser ran first, then sweeps
/// stale `source_file.state='live'` rows for that source to `missing`
/// (D15 / ADR 0006). The sweep runs per-parser rather than once at the end so
/// each source's state machine reflects the parser that just ran, regardless
/// of whether later parsers fail.
///
/// Returning `Vec<SourceSyncStats>` (not a richer outcome type) keeps the
/// driver thin: caller-side aggregation in `commands/sync.rs` already iterates
/// stats once to fold totals and `SourceSyncStatus` rows.
pub async fn drive(
    parsers: &[Box<dyn SourceParser>],
    store: &Store,
    writer: &mut SyncRunWriter,
    parallelism: usize,
    lock_wait_ms: u64,
) -> Result<Vec<SourceSyncStats>> {
    drive_with_events(DriveContext {
        parsers,
        store,
        writer,
        parallelism,
        lock_wait_ms,
        recent_cutoff: None,
        sender: None,
        cancel: &CancellationToken::new(),
        sweep_host_ids: vec![LOCAL_HOST_ID.to_string()],
    })
    .await
}

/// Parameter object for [`drive_with_events`]. Keeps the public driver call
/// readable as M2 adds RecentReady, progress streaming, and cancellation.
pub struct DriveContext<'a, 'b> {
    pub parsers: &'a [Box<dyn SourceParser>],
    pub store: &'a Store,
    pub writer: &'a mut SyncRunWriter,
    pub parallelism: usize,
    pub lock_wait_ms: u64,
    pub recent_cutoff: Option<DateTime<Utc>>,
    pub sender: Option<&'b mut mpsc::Sender<SyncEvent>>,
    pub cancel: &'a CancellationToken,
    /// Hosts whose live `source_file` rows may be swept after each parser.
    /// Local is always included by [`drive`]; callers of [`drive_with_events`]
    /// must pass the hosts that were actually parsed this run.
    pub sweep_host_ids: Vec<String>,
}

/// Same as [`drive`], but emits sync lifecycle events for JobRegistry and
/// `llmusage sync --json-events`.
pub async fn drive_with_events(ctx: DriveContext<'_, '_>) -> Result<Vec<SourceSyncStats>> {
    Ok(drive_with_rebuild(ctx, false, false).await?.stats)
}

pub(crate) struct DriveResult {
    pub(crate) stats: Vec<SourceSyncStats>,
    pub(crate) source_issues: SourceIssues,
    pub(crate) feedback: Vec<super::feedback::ParserFeedback>,
}

/// Antigravity rebuilds stage both native products before replacing history.
/// Grok rebuilds likewise publish only after validating the complete local replay.
pub(crate) async fn drive_with_rebuild(
    ctx: DriveContext<'_, '_>,
    rebuild: bool,
    allow_lossy_rebuild: bool,
) -> Result<DriveResult> {
    let (result, feedback) =
        super::feedback::collect(drive_with_rebuild_inner(ctx, rebuild, allow_lossy_rebuild)).await;
    let mut result = result?;
    result.feedback = feedback;
    Ok(result)
}

async fn drive_with_rebuild_inner(
    mut ctx: DriveContext<'_, '_>,
    rebuild: bool,
    allow_lossy_rebuild: bool,
) -> Result<DriveResult> {
    /*
     * ========================================================================
     * 步骤1：按注册顺序串行驱动每个 SourceParser
     * ========================================================================
     * 目标：
     * 1) 依次调用每个 parser 的 parse 方法
     * 2) 把外部锁等待耗时注入每个 source 的 stats
     * 3) 收集每源 SourceSyncStats 后返回
     */
    info!(
        event_code = "parsers.driver.01",
        parsers = ctx.parsers.len(),
        "开始驱动 SourceParser 列表"
    );

    let run_started_at = ctx.writer.run_started_at().to_string();
    let mut all_stats = Vec::with_capacity(ctx.parsers.len());
    let mut source_issues = SourceIssues::new();
    let antigravity_sources = ctx
        .parsers
        .iter()
        .map(|parser| parser.source())
        .filter(|source| source.is_antigravity())
        .collect::<Vec<_>>();
    let mut antigravity_finished = false;
    // Grok must finish replay validation and publication before an unrelated
    // source is cleared: a refused full rebuild must leave those rows intact.
    let mut parsers: Vec<_> = ctx.parsers.iter().collect();
    let mut pre_reset = Vec::new();
    if rebuild {
        parsers.sort_by_key(|parser| parser.source() != SourceKind::Grok);
        pre_reset = parsers
            .iter()
            .map(|p| p.source())
            .filter(|source| *source != SourceKind::Grok && !source.is_antigravity())
            .collect();
    }
    for parser in parsers {
        if ctx.cancel.is_cancelled() {
            emit(ctx.sender.as_deref_mut(), SyncEvent::Cancelled).await?;
            break;
        }
        if parser.source() != SourceKind::Grok && !pre_reset.is_empty() {
            ctx.store.reset_for_sources(&pre_reset, LOCAL_HOST_ID)?;
            pre_reset.clear();
        }
        let is_antigravity = parser.source().is_antigravity();
        if is_antigravity && antigravity_finished {
            continue;
        }
        crate::sync::policy::verify_parser_inputs(parser.source())?;
        // 1.1 调用 parser 的 parse 协议并注入锁等待耗时。
        //     进度事件经 try_send 非阻塞投递；通道满时丢弃并计数，
        //     供 profiling 观察背压丢弃率（不改变丢弃策略本身）。
        let progress_sender = ctx.sender.as_deref().cloned();
        let progress_dropped = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let sink_dropped = std::sync::Arc::clone(&progress_dropped);
        let mut progress_sink = move |event: SyncEvent| {
            if let Some(sender) = &progress_sender
                && sender.try_send(event).is_err()
            {
                sink_dropped.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        };
        let parse_started = std::time::Instant::now();
        let results = if is_antigravity {
            antigravity_finished = true;
            let result = super::sync_antigravity_family(
                ctx.store,
                ctx.writer,
                &antigravity_sources,
                rebuild,
                allow_lossy_rebuild,
                ctx.parallelism,
                ctx.recent_cutoff,
                ctx.cancel,
                ctx.sender.as_ref().map(|_| &mut progress_sink as _),
            )
            .await?;
            source_issues.extend(result.source_issues);
            result.stats
        } else if rebuild && ctx.recent_cutoff.is_none() && parser.source() == SourceKind::Grok {
            vec![
                super::grok::rebuild::run(
                    ctx.store,
                    ctx.writer,
                    allow_lossy_rebuild,
                    ctx.cancel,
                    ctx.sender.as_ref().map(|_| &mut progress_sink as _),
                )
                .await?,
            ]
        } else {
            vec![
                parser
                    .parse(
                        ctx.store,
                        ctx.writer,
                        ctx.parallelism,
                        ctx.recent_cutoff,
                        ctx.cancel,
                        ctx.sender.as_ref().map(|_| &mut progress_sink as _),
                    )
                    .await?,
            ]
        };
        crate::sync::policy::verify_parser_inputs(parser.source())?;
        for mut stats in results {
            stats.lock_wait_ms = ctx.lock_wait_ms;
            emit_parse_issues_log(&stats);
            let source = stats.source;
            tracing::debug!(event_code = "parsers.driver.02", source = %source,
                parse_wall_ms = parse_started.elapsed().as_millis() as u64,
                progress_dropped = progress_dropped.load(std::sync::atomic::Ordering::Relaxed),
                "source parse finished"
            );

            // 1.2 Parser-owned source inventory marks every candidate file seen in
            //     this run before parsing changed files. Driver only performs the
            //     stale-live sweep. If enumeration reported a non-fatal error,
            //     skip the sweep to avoid converting unreadable subtrees into
            //     false `missing` history.
            if stats.last_error.is_some()
                || ctx.cancel.is_cancelled()
                || (is_antigravity && ctx.recent_cutoff.is_some())
            {
                info!(event_code = "parsers.driver.03", source = %source, "source inventory incomplete; skipping missing sweep");
            } else {
                for host_id in &ctx.sweep_host_ids {
                    let files = ctx.store.source_files();
                    let swept = if host_id == LOCAL_HOST_ID {
                        let roots = crate::runtime::policy::input_roots(
                            source,
                            crate::sync::policy::location(source),
                        );
                        // Pi-family and Antigravity inventories store canonical
                        // paths. The other file parsers preserve lexical roots.
                        let canonical: Vec<_> = roots
                            .iter()
                            .filter_map(|path| path.canonicalize().ok())
                            .collect();
                        let mut roots = roots;
                        roots.extend(canonical);
                        files.sweep_local(source, &roots, &run_started_at)?
                    } else {
                        files.sweep_missing(source, host_id, &run_started_at)?
                    };
                    if swept > 0 {
                        info!(event_code = "parsers.driver.04", source = %source, host_id = %host_id, swept, "标记 missing 文件完成");
                    }
                }
            }

            emit(
                ctx.sender.as_deref_mut(),
                SyncEvent::SourceFinished {
                    source,
                    stats: stats.clone(),
                },
            )
            .await?;
            all_stats.push(stats);
        }
    }

    info!(
        event_code = "parsers.driver.05",
        sources = all_stats.len(),
        "完成 SourceParser 列表驱动"
    );
    Ok(DriveResult {
        stats: all_stats,
        source_issues,
        feedback: Vec::new(),
    })
}

fn emit_parse_issues_log(stats: &SourceSyncStats) {
    if stats.parse_issues.summary_text().is_none() {
        return;
    }
    let reasons = stats
        .parse_issues
        .samples
        .iter()
        .map(|sample| sample.reason.as_str())
        .filter(|reason| !reason.is_empty())
        .collect::<Vec<_>>()
        .join(",");
    info!(event_code = "parsers.driver.06", source = %stats.source,
        malformed = stats.parse_issues.malformed_lines,
        oversized = stats.parse_issues.oversized_lines,
        skipped = stats.parse_issues.skipped_lines,
        accounting = stats.parse_issues.accounting_anomaly_lines,
        reasons = reasons.as_str(),
        "parse issues"
    );
}

async fn emit(sender: Option<&mut mpsc::Sender<SyncEvent>>, event: SyncEvent) -> Result<()> {
    if let Some(sender) = sender {
        sender.send(event).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ParseIssueKind, ParseIssues, SourceKind};
    use std::io::{self, Write};
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Buffer(Arc<Mutex<Vec<u8>>>);

    impl Write for Buffer {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().expect("buffer").extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn parse_issue_info_event_includes_source_counts_and_reasons() {
        let buf = Buffer::default();
        let writer = buf.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::INFO)
            .with_writer(move || writer.clone())
            .with_ansi(false)
            .finish();
        let mut issues = ParseIssues::default();
        issues.record(
            SourceKind::Zcode,
            "hash",
            0,
            ParseIssueKind::Skipped,
            "zcode_unfinished:error:invalid_request",
        );
        let stats = SourceSyncStats {
            source: SourceKind::Zcode,
            parse_issues: issues,
            ..SourceSyncStats::default()
        };
        tracing::subscriber::with_default(subscriber, || {
            emit_parse_issues_log(&stats);
        });
        let text = String::from_utf8(buf.0.lock().expect("buffer").clone()).expect("utf8");
        assert!(text.contains("zcode"), "{text}");
        assert!(text.contains("skipped"), "{text}");
        assert!(
            text.contains("zcode_unfinished:error:invalid_request"),
            "{text}"
        );
    }
}
