//! Sync application engine: parser selection, rebuild/repair, remote import,
//! status persistence, and summary construction.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    future::Future,
    time::{Duration, Instant},
};

use super::failure::{FailureKind, RebuildRisk, SyncFailure};
use super::notices::{self, NoticeSink, RunNotice};
use anyhow::Result;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use tracing::{error, info};

use crate::{
    app::AppContext,
    models::SourceKind,
    parsers::{SourceSyncStats, SyncEvent, driver},
    registry,
    remote::{RemoteImporter, ShardSource, SshShardSource, transport::JobSshSource},
    store::{HolderKind, LOCAL_HOST_ID, SourceSyncStatus, Store, SyncStatusStore},
    sync::types::{SyncRunOptions, SyncSummary},
};

async fn run_tracked<T, Fut, S>(
    store: &Store,
    command: &str,
    body: Fut,
    success_summary: S,
) -> Result<T>
where
    Fut: Future<Output = Result<T>>,
    S: FnOnce(&T) -> Option<String>,
{
    let run_id = store.run_log().record_run_start(command)?;
    info!(
        event_code = "sync.engine.01",
        command, run_id, "run started"
    );
    match body.await {
        Ok(value) => {
            let summary = success_summary(&value);
            store
                .run_log()
                .finish_run(run_id, "success", summary.as_deref(), None)?;
            info!(
                event_code = "sync.engine.02",
                command,
                run_id,
                status = "success",
                summary = summary.as_deref().unwrap_or(""),
                "run finished"
            );
            Ok(value)
        }
        Err(err) => {
            if let Err(finish_err) =
                store
                    .run_log()
                    .finish_run(run_id, "failed", None, Some(&format!("{err:#}")))
            {
                return Err(err.context(format!(
                    "记录 {command} 失败 run_log 时也失败: {finish_err}"
                )));
            }
            let failure = crate::sync::failure::log_facts(&err);
            error!(event_code = "sync.engine.03", command,
                failure_code = failure.as_ref().map(|(code, _)| *code),
                failure_facts = failure.as_ref().map(|(_, facts)| facts.as_str()),
                run_id,
                status = "failed",
                error = %err,
                "run failed"
            );
            Err(err)
        }
    }
}

pub async fn run_once(_app: &AppContext, store: &Store, lock_wait_ms: u64) -> Result<SyncSummary> {
    run_once_with_options(_app, store, lock_wait_ms, &SyncRunOptions::default(), None).await
}

pub async fn run_store_once_with_options(
    store: &Store,
    options: &SyncRunOptions,
) -> Result<SyncSummary> {
    run_store_once_with_remote_source(store, options, &SshShardSource::default(), None).await
}

/// Like [`run_store_once_with_options`], with an injected shard source for tests.
pub async fn run_store_once_with_remote_source(
    store: &Store,
    options: &SyncRunOptions,
    remote_source: &dyn ShardSource,
    sender: Option<&mut mpsc::Sender<SyncEvent>>,
) -> Result<SyncSummary> {
    let policy = super::policy::current(&store.paths)?;
    let resolved = policy.resolve(options)?;
    let options = &resolved;
    let lock_started = Instant::now();
    let lock = store.acquire_worker_lock_with(Duration::from_secs(30), HolderKind::Cli)?;
    let fenced_store = lock.fenced_store();
    let heartbeat = lock.start_default_heartbeat();
    let lock_wait_ms = lock_started.elapsed().as_millis().min(u64::MAX as u128) as u64;
    fenced_store.bootstrap()?;
    fenced_store.run_log().recover_running_usage_import_runs()?;
    let command_name = if options.rebuild {
        "sync --rebuild"
    } else {
        "sync"
    };
    let cancel = CancellationToken::new();
    let summary = run_tracked(
        &fenced_store,
        command_name,
        super::policy::scope(
            Some(policy),
            Box::pin(run_once_locked_with_remote_source(
                &fenced_store,
                lock_wait_ms,
                options,
                sender,
                &cancel,
                remote_source,
                None,
            )),
        ),
        |item| Some(item.summary_text()),
    )
    .await?;
    drop(heartbeat);
    drop(lock);
    Ok(summary)
}

pub async fn run_once_with_options(
    app: &AppContext,
    store: &Store,
    lock_wait_ms: u64,
    options: &SyncRunOptions,
    sender: Option<&mut mpsc::Sender<SyncEvent>>,
) -> Result<SyncSummary> {
    run_once_with_cancel(
        app,
        store,
        lock_wait_ms,
        options,
        sender,
        &CancellationToken::new(),
    )
    .await
}

pub async fn run_once_with_cancel(
    _app: &AppContext,
    store: &Store,
    lock_wait_ms: u64,
    options: &SyncRunOptions,
    sender: Option<&mut mpsc::Sender<SyncEvent>>,
    cancel: &CancellationToken,
) -> Result<SyncSummary> {
    run_once_with_feedback(_app, store, lock_wait_ms, options, sender, cancel, None).await
}

pub(crate) async fn run_once_with_feedback(
    _app: &AppContext,
    store: &Store,
    lock_wait_ms: u64,
    options: &SyncRunOptions,
    sender: Option<&mut mpsc::Sender<SyncEvent>>,
    cancel: &CancellationToken,
    feedback: Option<NoticeSink<'_>>,
) -> Result<SyncSummary> {
    let policy = super::policy::current(&store.paths)?;
    let resolved = policy.resolve(options)?;
    let operation = store.write_operation(HolderKind::Library)?;
    super::policy::scope(
        Some(policy),
        Box::pin(run_once_locked_with_remote_source(
            &operation.store,
            lock_wait_ms,
            &resolved,
            sender,
            cancel,
            &JobSshSource(cancel),
            feedback,
        )),
    )
    .await
}

/// Hosts that this `llmusage sync` run actually reached.
///
/// `contacted` is an in-memory set for this run. Do not compare
/// `host.last_contacted_at` to wall clock for missing-sweep or lossy-rebuild
/// control flow: same-second consecutive syncs lose that comparison
/// (`common/util.rs`).
struct RemoteRunOutcome {
    targets: Vec<crate::store::Host>,
    contacted: BTreeSet<String>,
    skipped: BTreeMap<String, String>,
}

pub(super) async fn run_once_locked(
    store: &Store,
    lock_wait_ms: u64,
    options: &SyncRunOptions,
    sender: Option<&mut mpsc::Sender<SyncEvent>>,
    cancel: &CancellationToken,
) -> Result<SyncSummary> {
    run_once_locked_with_feedback(store, lock_wait_ms, options, sender, cancel, None).await
}

pub(super) async fn run_once_locked_with_feedback(
    store: &Store,
    lock_wait_ms: u64,
    options: &SyncRunOptions,
    sender: Option<&mut mpsc::Sender<SyncEvent>>,
    cancel: &CancellationToken,
    feedback: Option<NoticeSink<'_>>,
) -> Result<SyncSummary> {
    run_once_locked_with_remote_source(
        store,
        lock_wait_ms,
        options,
        sender,
        cancel,
        &JobSshSource(cancel),
        feedback,
    )
    .await
}

async fn run_once_locked_with_remote_source(
    store: &Store,
    lock_wait_ms: u64,
    options: &SyncRunOptions,
    sender: Option<&mut mpsc::Sender<SyncEvent>>,
    cancel: &CancellationToken,
    remote_source: &dyn ShardSource,
    feedback: Option<NoticeSink<'_>>,
) -> Result<SyncSummary> {
    let policy = super::policy::current(&store.paths)?;
    let discovery = super::policy::Discovery::new(&policy, options)?;
    discovery
        .run(Box::pin(run_with_discovery(
            store,
            lock_wait_ms,
            options,
            sender,
            cancel,
            remote_source,
            feedback,
            &policy,
        )))
        .await
}

#[allow(clippy::too_many_arguments)]
async fn run_with_discovery(
    store: &Store,
    lock_wait_ms: u64,
    options: &SyncRunOptions,
    mut sender: Option<&mut mpsc::Sender<SyncEvent>>,
    cancel: &CancellationToken,
    remote_source: &dyn ShardSource,
    feedback: Option<NoticeSink<'_>>,
    policy: &crate::runtime::policy::SharedPolicy,
) -> Result<SyncSummary> {
    let resolved = policy.resolve(options)?;
    let options = &resolved;
    let request = options.validate()?;
    let selected = |source| {
        options.source.map_or_else(
            || options.rebuild || policy.enabled_sources().contains(&source),
            |only| source == only,
        )
    };
    let remote_hosts = store
        .hosts()
        .list()?
        .into_iter()
        .filter(|host| policy.host_enabled(host))
        .collect::<Vec<_>>();
    // 等锁期间被移除或替换的主机不能当作同步成功，也不能沿用旧确认。
    super::preview::verify_hosts(&remote_hosts)?;
    let no_targets = !options.rebuild
        && options.source.is_none()
        && policy.enabled_sources().is_empty()
        && remote_hosts.is_empty();
    if !no_targets {
        // Drop both pending requests on cancellation, before discovery can
        // read inputs or a rebuild can reset any history.
        tokio::select! {
            biased;
            _ = cancel.cancelled() => {}
            result = crate::sync::pricing_refresh::refresh_pricing_if_needed(store, options) => result?,
        }
    }
    if no_targets || cancel.is_cancelled() {
        if cancel.is_cancelled() {
            notices::emit(feedback, RunNotice::Cancelled);
        }
        return Ok(SyncSummary {
            sources: Vec::new(),
            total_seen: 0,
            total_inserted: 0,
            stored_events: stored_event_count(store, options.source)?,
        });
    }
    // An approved directory may have been repointed during an online fetch.
    // Compare against the original policy without loading later settings.
    super::preview::verify_inputs(policy)?;
    /*
     * ========================================================================
     * 步骤2：执行三阶段同步流水线
     * ========================================================================
     * 目标：
     * 1) 用 SourceParser 注册表替代硬列三连
     * 2) 由 driver 串行驱动并注入锁等待耗时
     * 3) 单 writer 顺序提交 reset / event / cursor
     * 4) 最后刷新每源诊断状态
     */
    info!(event_code = "sync.engine.04", "开始执行 sync 三阶段流水线");
    let pipeline_started = Instant::now();

    let mut parsers = registry::registered_parsers()
        .into_iter()
        .filter(|parser| selected(parser.source()))
        .collect::<Vec<_>>();
    let parser_sources = parsers
        .iter()
        .map(|parser| parser.source())
        .collect::<Vec<_>>();
    refuse_omp_before_pi_split_migration(store, &parser_sources)?;

    let mut remote_outcome = RemoteRunOutcome {
        targets: remote_hosts,
        contacted: BTreeSet::from([LOCAL_HOST_ID.to_string()]),
        skipped: BTreeMap::new(),
    };

    // Ordinary sync must not reset or parse legacy sources: mixing new
    // accounting into kept rows is forbidden. Cancel after detect still skips.
    if options.rebuild && options.recent_days.is_some() {
        for &source in parser_sources.iter().filter(|s| s.is_antigravity()) {
            if store.has_legacy_token_accounting(source)? {
                anyhow::bail!(
                    "Legacy Antigravity history requires a complete rebuild; run `llmusage sync --rebuild --source {source}` without `--recent-days`"
                );
            }
        }
    }
    // Pin one boundary: preflight must never count rows the actual replay skips.
    let recent_cutoff = request.recent_cutoff(chrono::Utc::now());
    let mut skipped_legacy = if options.rebuild {
        preflight_rebuild(
            store,
            options,
            &parser_sources,
            &remote_outcome.contacted,
            recent_cutoff.map(|time| time.timestamp_millis()),
        )?;
        BTreeSet::new()
    } else {
        let legacy = legacy_token_accounting_sources_for(store, &parser_sources)?;
        if !legacy.is_empty() {
            let source_names = source_names(&legacy);
            tracing::warn!(event_code = "sync.engine.05", sources = %source_names,
                "skipped legacy token accounting sources"
            );
            exclude_legacy_sources_from_write_set(&mut parsers, &legacy);
        }
        legacy.into_iter().collect()
    };

    let antigravity_selected = parser_sources.iter().any(|s| s.is_antigravity());

    let antigravity_coverage = if antigravity_selected && !options.rebuild {
        Some(crate::parsers::check_antigravity_coverage(store)?)
    } else {
        None
    };

    let mut accepted_antigravity = BTreeSet::new();
    let mut prompt_attempted = false;
    let can_prompt = !options.rebuild
        && !options.json_events
        && options.recent_days.is_none()
        && !cancel.is_cancelled();

    if let (true, Some(prompt), Some(coverage_map)) =
        (can_prompt, &options.recovery_prompt, &antigravity_coverage)
    {
        for source in [SourceKind::Antigravity, SourceKind::AntigravityIde] {
            if let Some(cov) = coverage_map
                .get(&source)
                .filter(|c| selected(source) && c.can_prompt_for_loss())
            {
                prompt_attempted = true;
                notices::emit(
                    feedback,
                    RunNotice::RecoveryOffered {
                        source,
                        coverage: cov.clone(),
                    },
                );
                let choice = prompt(source, cov);
                notices::emit(
                    feedback,
                    RunNotice::RecoveryChoice {
                        source,
                        accepted: choice
                            == crate::sync::types::AntigravityRecoveryChoice::AcceptLoss,
                    },
                );
                if choice == crate::sync::types::AntigravityRecoveryChoice::AcceptLoss {
                    accepted_antigravity.insert(source);
                }
            }
        }
    }

    if !accepted_antigravity.is_empty() {
        parsers.retain(|p| !accepted_antigravity.contains(&p.source()));
        for source in &accepted_antigravity {
            skipped_legacy.remove(source);
        }
    }

    // 2.1 计算并发度并按 source 顺序解析 + 即时写入
    let parallelism = request.parallelism();
    let provider_index = crate::domain::provider_map::ProviderIndex::resolve_for_sync(
        options.provider_map.as_deref(),
    )?;
    let mut writer = store.begin_sync_run_with_provider_index(provider_index)?;
    super::preview::bind_writer(&mut writer);
    if !options.rebuild {
        writer.resume_candidates = parser_sources;
    }
    let parserless_sources = match options.source {
        Some(source)
            if registry::source_descriptor(source)
                .is_some_and(|descriptor| !descriptor.capabilities.parser) =>
        {
            vec![source]
        }
        Some(_) => Vec::new(),
        None => registry::registered_source_descriptors()
            .iter()
            .filter(|descriptor| !descriptor.capabilities.parser)
            .map(|descriptor| descriptor.kind)
            .collect(),
    };
    let driver_started = Instant::now();
    let drive_result = driver::drive_with_rebuild(
        driver::DriveContext {
            parsers: &parsers,
            store,
            writer: &mut writer,
            parallelism,
            lock_wait_ms,
            recent_cutoff,
            sender: sender.as_deref_mut(),
            cancel,
            sweep_host_ids: vec![LOCAL_HOST_ID.to_string()],
        },
        options.rebuild,
        options.allow_lossy_rebuild,
    )
    .await;
    let drive_result = drive_result?;
    let mut source_issues = drive_result.source_issues;
    let parser_feedback = drive_result.feedback;
    let mut sources = drive_result.stats;

    // Rebuild accepted Antigravity sources in the same worker lock and process
    let rebuild_sources: Vec<SourceKind> = [SourceKind::Antigravity, SourceKind::AntigravityIde]
        .into_iter()
        .filter(|s| accepted_antigravity.contains(s))
        .collect();

    if !rebuild_sources.is_empty() && !cancel.is_cancelled() {
        let progress_sender = sender.as_deref().cloned();
        let mut progress_sink = move |event: SyncEvent| {
            if let Some(sender) = &progress_sender {
                let _ = sender.try_send(event);
            }
        };
        let rebuild_result = crate::parsers::sync_antigravity_family(
            store,
            &mut writer,
            &rebuild_sources,
            true, // rebuild
            true, // allow_lossy_rebuild
            parallelism,
            None, // recent_cutoff = None (unbounded)
            cancel,
            Some(&mut progress_sink),
        )
        .await;
        let run_started_at = writer.run_started_at().to_string();

        match rebuild_result {
            Ok(result) => {
                for mut stat in result.stats {
                    stat.lock_wait_ms = lock_wait_ms;
                    let source = stat.source;
                    if stat.last_error.is_none() && !cancel.is_cancelled() {
                        store.mark_current_token_accounting(source)?;
                        let swept = store.source_files().sweep_missing(
                            source,
                            LOCAL_HOST_ID,
                            &run_started_at,
                        )?;
                        if swept > 0 {
                            info!(event_code = "sync.engine.06", source = %source, swept, "标记 missing 文件完成");
                        }
                    } else {
                        info!(event_code = "sync.engine.07", source = %source,
                            "source inventory incomplete; skipping missing sweep"
                        );
                    }
                    emit_sync_event(
                        sender.as_deref_mut(),
                        SyncEvent::SourceFinished {
                            source,
                            stats: stat.clone(),
                        },
                    )
                    .await?;
                    sources.push(stat);
                }
                for (source, issues) in result.source_issues {
                    source_issues.entry(source).or_default().extend(issues);
                }
            }
            Err(err) => {
                tracing::error!(event_code = "sync.engine.08", error = %err, "Antigravity lossy rebuild failed");
                for source in &rebuild_sources {
                    notices::emit(
                        feedback,
                        RunNotice::SourceFailed {
                            source: *source,
                            failure: notices::SourceFailure::Other {
                                detail: err.to_string(),
                            },
                        },
                    );
                    let stored_events = stored_events_for_source(store, *source)?;
                    let stat = SourceSyncStats {
                        source: *source,
                        stored_events,
                        lock_wait_ms,
                        last_error: Some(format!("rebuild failed: {err}")),
                        ..Default::default()
                    };
                    info!(event_code = "sync.engine.09", source = %source,
                        "source inventory incomplete; skipping missing sweep"
                    );
                    emit_sync_event(
                        sender.as_deref_mut(),
                        SyncEvent::SourceFinished {
                            source: *source,
                            stats: stat.clone(),
                        },
                    )
                    .await?;
                    sources.push(stat);
                }
            }
        }
    } else {
        for source in &rebuild_sources {
            skipped_legacy.insert(*source);
        }
    }

    // 首个解析器开始前就可能中断，此时甚至没有来源统计可供收尾判断。
    let local_interrupted =
        cancel.is_cancelled() && (!parsers.is_empty() || !rebuild_sources.is_empty());
    for source in &sources {
        if !cancel.is_cancelled() && source.last_error.is_none() {
            source_issues.entry(source.source).or_default();
        }
    }
    tracing::debug!(
        event_code = "sync.engine.10",
        driver_ms = driver_started.elapsed().as_millis() as u64,
        "driver finished"
    );
    let mut total_seen = 0usize;
    let mut total_inserted = 0usize;
    let mut sync_statuses = Vec::new();
    let mut source_stats = Vec::with_capacity(sources.len());

    let stored_query_started = Instant::now();
    let mut stored_queries = 0u64;
    for mut source in sources {
        total_seen += source.events_seen;
        total_inserted += source.events_inserted;
        source.stored_events = stored_events_for_source(store, source.source)?;
        stored_queries += 1;
        let native_antigravity = source.source.is_antigravity();
        let mut legacy_accounting =
            native_antigravity && store.has_legacy_token_accounting(source.source)?;
        let mut accounting_warning = if legacy_accounting {
            Some(SyncStatusStore::legacy_repair_warning(source.source))
        } else if source.source == SourceKind::Antigravity {
            store.retained_antigravity_history_warning(LOCAL_HOST_ID)?
        } else {
            None
        };
        if accounting_warning.is_some() && !legacy_accounting {
            notices::emit(
                feedback,
                RunNotice::RetainedHistory {
                    source: source.source,
                    retained: source.stored_events,
                },
            );
        }

        if native_antigravity {
            if accepted_antigravity.contains(&source.source) {
                if source.last_error.is_none() {
                    legacy_accounting = false;
                    accounting_warning = None;
                }
            } else if let Some(cov) = antigravity_coverage
                .as_ref()
                .and_then(|m| m.get(&source.source))
                .filter(|cov| {
                    cov.can_prompt_for_loss()
                        || cov.unreadable_count > 0
                        || cov.discovery_incomplete
                })
            {
                let notice = antigravity_coverage_notice(
                    source.source,
                    cov,
                    options,
                    prompt_attempted && !accepted_antigravity.contains(&source.source),
                    feedback,
                );
                source.last_error = Some(notice.clone());
                source.files_processed = cov.discovered_count;
                source.changed_files = 0;
                source.bytes_scanned = 0;
                source.write_ms = 0;
                source.events_seen = 0;
                source.events_inserted = 0;
                source.inserted_usage = Default::default();
                accounting_warning = Some(notice);
            }
        }
        sync_statuses.push(SourceSyncStatus {
            source: source.source.as_str().to_string(),
            files_processed: source.files_processed as i64,
            changed_files: source.changed_files as i64,
            bytes_scanned: source.bytes_scanned as i64,
            events_seen: source.events_seen as i64,
            events_replayed: source.events_replayed as i64,
            events_inserted: source.events_inserted as i64,
            stored_events: source.stored_events as i64,
            token_accounting_version: if native_antigravity
                || (source.source == SourceKind::Grok && recent_cutoff.is_some())
            {
                store.token_accounting_version(source.source)?
            } else {
                Some(crate::store::expected_token_accounting_version(
                    source.source,
                ))
            },
            legacy_token_accounting: legacy_accounting,
            token_accounting_warning: accounting_warning,
            parse_ms: source.parse_ms as i64,
            write_ms: source.write_ms as i64,
            lock_wait_ms: source.lock_wait_ms as i64,
            parse_issues: source.parse_issues.clone(),
            updated_at: crate::util::now_utc(),
        });
        source_stats.push(source);
    }
    for source in &skipped_legacy {
        let grok_inputs = if *source == SourceKind::Grok {
            Some(crate::parsers::grok::rebuild::inspect_inputs(store)?)
        } else {
            None
        };
        let stored_events = if grok_inputs.is_some() {
            store.host_source_event_count(LOCAL_HOST_ID, *source)? as usize
        } else {
            stored_events_for_source(store, *source)?
        };
        stored_queries += 1;
        notices::emit(
            feedback,
            RunNotice::LegacySkipped {
                source: *source,
                retained: stored_events,
                grok_inputs,
            },
        );
        let native_antigravity = source.is_antigravity();
        let (files_processed, notice) = if native_antigravity {
            if let Some(coverage_map) = &antigravity_coverage {
                if let Some(cov) = coverage_map.get(source) {
                    let recoverable = cov.can_prompt_for_loss();
                    let blocked = cov.unreadable_count > 0 || cov.discovery_incomplete;
                    if recoverable || blocked {
                        let notice = antigravity_coverage_notice(
                            *source,
                            cov,
                            options,
                            prompt_attempted && !accepted_antigravity.contains(source),
                            feedback,
                        );
                        if !cancel.is_cancelled() {
                            let issues = source_issues.entry(*source).or_default();
                            if cov.missing_count > 0 {
                                crate::domain::source_diagnostics::SourceIssue::record(
                                    issues,
                                    crate::domain::source_diagnostics::SourceIssueCode::TrackedMemberMissing,
                                    cov.missing_count as u64,
                                );
                            }
                            if cov.out_of_scope_count > 0 {
                                crate::domain::source_diagnostics::SourceIssue::record(
                                    issues,
                                    crate::domain::source_diagnostics::SourceIssueCode::TrackedMemberOutOfScope,
                                    cov.out_of_scope_count as u64,
                                );
                            }
                            if cov.unreadable_count > 0 {
                                crate::domain::source_diagnostics::SourceIssue::record(
                                    issues,
                                    crate::domain::source_diagnostics::SourceIssueCode::TrackedMemberUnreadable,
                                    cov.unreadable_count as u64,
                                );
                            }
                            if cov.discovery_incomplete {
                                crate::domain::source_diagnostics::SourceIssue::record(
                                    issues,
                                    crate::domain::source_diagnostics::SourceIssueCode::DiscoveryIncomplete,
                                    1,
                                );
                            }
                        }
                        (cov.discovered_count, notice)
                    } else {
                        (0, SyncStatusStore::legacy_repair_warning(*source))
                    }
                } else {
                    (0, SyncStatusStore::legacy_repair_warning(*source))
                }
            } else {
                (0, SyncStatusStore::legacy_repair_warning(*source))
            }
        } else {
            (0, SyncStatusStore::legacy_repair_warning(*source))
        };

        sync_statuses.push(SourceSyncStatus {
            source: source.as_str().to_string(),
            files_processed: files_processed as i64,
            changed_files: 0,
            bytes_scanned: 0,
            events_seen: 0,
            events_replayed: 0,
            events_inserted: 0,
            stored_events: stored_events as i64,
            token_accounting_version: store.token_accounting_version(*source)?,
            legacy_token_accounting: true,
            token_accounting_warning: Some(notice.clone()),
            parse_ms: 0,
            write_ms: 0,
            lock_wait_ms: lock_wait_ms as i64,
            parse_issues: store
                .sync_status()
                .load_parse_issues(LOCAL_HOST_ID, *source)?,
            updated_at: crate::util::now_utc(),
        });
        source_stats.push(SourceSyncStats {
            source: *source,
            files_processed,
            stored_events,
            lock_wait_ms,
            last_error: Some(notice),
            ..SourceSyncStats::default()
        });
    }
    for source in parserless_sources {
        let stored_events = stored_events_for_source(store, source)?;
        stored_queries += 1;
        sync_statuses.push(SourceSyncStatus {
            source: source.as_str().to_string(),
            files_processed: 0,
            changed_files: 0,
            bytes_scanned: 0,
            events_seen: 0,
            events_replayed: 0,
            events_inserted: 0,
            stored_events: stored_events as i64,
            token_accounting_version: store.token_accounting_version(source)?,
            legacy_token_accounting: store.has_legacy_token_accounting(source)?,
            token_accounting_warning: None,
            parse_ms: 0,
            write_ms: 0,
            lock_wait_ms: lock_wait_ms as i64,
            parse_issues: Default::default(),
            updated_at: crate::util::now_utc(),
        });
        source_stats.push(SourceSyncStats {
            source,
            stored_events,
            lock_wait_ms,
            ..SourceSyncStats::default()
        });
    }
    let descriptor_order: HashMap<&'static str, usize> = registry::registered_source_descriptors()
        .iter()
        .enumerate()
        .map(|(i, d)| (d.kind.as_str(), i))
        .collect();
    source_stats.sort_by_key(|s| {
        descriptor_order
            .get(s.source.as_str())
            .copied()
            .unwrap_or(usize::MAX)
    });
    sync_statuses.sort_by_key(|s| {
        descriptor_order
            .get(s.source.as_str())
            .copied()
            .unwrap_or(usize::MAX)
    });
    let remote_interrupted = import_registered_remotes(
        store,
        &mut writer,
        sender.as_deref_mut(),
        cancel,
        remote_source,
        &mut remote_outcome,
        feedback,
    )
    .await?;
    if !remote_outcome.skipped.is_empty() {
        tracing::warn!(
            event_code = "sync.engine.11",
            skipped = remote_outcome.skipped.len(),
            "skipped unreachable remote hosts"
        );
    }
    writer.finish_sync_run()?;
    tracing::debug!(
        event_code = "sync.engine.12",
        stored_query_ms = stored_query_started.elapsed().as_millis() as u64,
        stored_queries,
        "stored_events queries finished"
    );
    let mut interrupted = local_interrupted || remote_interrupted;
    if !interrupted {
        // 保持整批认证共用一次取消判定；只有确实跳过认证才算中断。
        let cancel_accounting = cancel.is_cancelled();
        for source in &source_stats {
            // Record-level faults (malformed/oversized lines) skip single lines;
            // every row this run wrote still follows the current contract.
            // Withholding the marker for them turned fresh imports into
            // permanent "legacy" sources that even `--rebuild` could not clear.
            if skipped_legacy.contains(&source.source)
                || source.last_error.is_some()
                || source_issues
                    .get(&source.source)
                    .is_some_and(|issues| !issues.is_empty())
            {
                continue;
            }
            // These sources already certified their version in the usage transaction.
            if ((options.rebuild || recent_cutoff.is_some()) && source.source == SourceKind::Grok)
                || source.source.is_antigravity()
            {
                continue;
            }
            if registry::source_descriptor(source.source)
                .is_some_and(|descriptor| descriptor.capabilities.parser)
            {
                if cancel_accounting {
                    interrupted = true;
                    break;
                }
                store.mark_current_token_accounting(source.source)?;
            }
        }
    }
    if interrupted {
        notices::emit(feedback, RunNotice::Cancelled);
    }
    store.sync_status().save_source_sync_statuses_with_issues(
        "local",
        &sync_statuses,
        &source_issues,
    )?;
    if recent_cutoff.is_some() && !interrupted {
        let cancel_recent = cancel.is_cancelled();
        for source in &source_stats {
            if skipped_legacy.contains(&source.source) {
                continue;
            }
            if source.source.is_antigravity()
                && (source.last_error.is_some()
                    || source_issues
                        .get(&source.source)
                        .is_some_and(|issues| !issues.is_empty()))
            {
                continue;
            }
            if cancel_recent {
                notices::emit(feedback, RunNotice::Cancelled);
                break;
            }
            store.sync_status().mark_recent_completed(
                source.source,
                "local",
                crate::util::now_utc(),
            )?;
            if let Some(sender) = sender.as_deref_mut() {
                sender
                    .send(SyncEvent::RecentReady {
                        source: source.source,
                    })
                    .await?;
            }
        }
    }

    let stored_events = stored_event_count(store, options.source)?;
    let stats = source_stats;
    for (source, issues) in &source_issues {
        for issue in issues {
            notices::emit(
                feedback,
                RunNotice::SourceIssue {
                    source: *source,
                    issue: issue.clone(),
                },
            );
        }
    }
    let mut described_failures = BTreeSet::new();
    for hint in parser_feedback {
        match hint {
            crate::parsers::feedback::ParserFeedback::Inventory { source, diagnostic } => {
                described_failures.insert(source);
                notices::emit(
                    feedback,
                    RunNotice::SourceFailed {
                        source,
                        failure: notices::SourceFailure::Inventory { diagnostic },
                    },
                );
            }
            crate::parsers::feedback::ParserFeedback::SqliteOpenFailed { source } => {
                described_failures.insert(source);
                notices::emit(
                    feedback,
                    RunNotice::SourceFailed {
                        source,
                        failure: notices::SourceFailure::SqliteOpen,
                    },
                );
            }
        }
    }
    for stat in &stats {
        let described = described_failures.contains(&stat.source)
            || skipped_legacy.contains(&stat.source)
            || source_issues
                .get(&stat.source)
                .is_some_and(|issues| !issues.is_empty())
            || antigravity_coverage
                .as_ref()
                .and_then(|coverage| coverage.get(&stat.source))
                .is_some_and(|coverage| {
                    coverage.can_prompt_for_loss()
                        || coverage.unreadable_count > 0
                        || coverage.discovery_incomplete
                });
        if !described
            && !stat.absent
            && let Some(detail) = &stat.last_error
        {
            notices::emit(
                feedback,
                RunNotice::SourceFailed {
                    source: stat.source,
                    failure: notices::SourceFailure::Other {
                        detail: detail.clone(),
                    },
                },
            );
        }
    }
    tracing::debug!(
        event_code = "sync.engine.13",
        pipeline_ms = pipeline_started.elapsed().as_millis() as u64,
        "sync pipeline finished"
    );
    info!(event_code = "sync.engine.14", "完成 sync 三阶段流水线");
    Ok(SyncSummary {
        sources: stats,
        total_seen,
        total_inserted,
        stored_events,
    })
}

fn stored_event_count(store: &Store, source: Option<SourceKind>) -> Result<usize> {
    let conn = store.open_connection()?;
    let count: i64 = if let Some(source) = source {
        conn.query_row(
            "SELECT COUNT(*) FROM usage_event WHERE source = ?1",
            [source.as_str()],
            |row| row.get(0),
        )?
    } else {
        conn.query_row("SELECT COUNT(*) FROM usage_event", [], |row| row.get(0))?
    };
    Ok(count.max(0) as usize)
}

fn stored_events_for_source(store: &Store, source: SourceKind) -> Result<usize> {
    stored_event_count(store, Some(source))
}

/// Keep the canonical stored detail and the human-facing notice on the same decision.
fn antigravity_coverage_notice(
    source: SourceKind,
    coverage: &crate::parsers::antigravity::AntigravityProductCoverage,
    options: &SyncRunOptions,
    kept: bool,
    feedback: Option<NoticeSink<'_>>,
) -> String {
    let interactive = options.interactive_terminal && source != SourceKind::AntigravityApp;
    let windowed = options.recent_days.is_some();
    notices::emit(
        feedback,
        RunNotice::Coverage {
            source,
            coverage: coverage.clone(),
            interactive,
            windowed,
            kept,
        },
    );
    if coverage.can_prompt_for_loss() {
        crate::parsers::format_antigravity_notice(source, coverage, interactive, windowed, kept)
    } else {
        crate::parsers::format_antigravity_blocked_notice(coverage)
    }
}

fn preflight_rebuild(
    store: &Store,
    options: &SyncRunOptions,
    parser_sources: &[SourceKind],
    contacted: &BTreeSet<String>,
    recent_cutoff_ms: Option<i64>,
) -> Result<()> {
    let mut rebuild_sources = rebuild_sources(options.source, parser_sources)?;
    if rebuild_sources.contains(&SourceKind::Grok) {
        if options.recent_days.is_some() {
            anyhow::ensure!(
                !store.has_legacy_token_accounting(SourceKind::Grok)?,
                "Legacy Grok history requires a complete rebuild; remove --recent-days"
            );
            // Current Grok uses bounded incremental parsing, without a reset.
            rebuild_sources.retain(|source| *source != SourceKind::Grok);
        } else {
            crate::parsers::grok::rebuild::inspect_inputs(store)?
                .validate(options.allow_lossy_rebuild)?;
        }
    }
    assert_lossless_rebuild(
        store,
        options,
        &rebuild_sources,
        contacted,
        recent_cutoff_ms,
    )
}

fn exclude_legacy_sources_from_write_set(
    parsers: &mut Vec<Box<dyn crate::parsers::SourceParser>>,
    skip: &[SourceKind],
) {
    parsers.retain(|parser| !skip.contains(&parser.source()));
}

fn assert_lossless_rebuild(
    store: &Store,
    options: &SyncRunOptions,
    rebuild_sources: &[SourceKind],
    contacted: &BTreeSet<String>,
    recent_cutoff_ms: Option<i64>,
) -> Result<()> {
    if options.allow_lossy_rebuild {
        return Ok(());
    }

    let risks = lossy_rebuild_risks(store, rebuild_sources, contacted, recent_cutoff_ms)?;
    if risks.is_empty() {
        return Ok(());
    }

    let details = format_lossy_rebuild_risks(&risks);
    Err(SyncFailure::new(FailureKind::LossyRebuild { risks: risks.iter().map(|risk| RebuildRisk { host_id: risk.host_id.clone(), source: risk.source, missing_files: risk.missing_file_count, protected_events: risk.protected_event_count }).collect() }, format!(
        "Refusing lossy sync --rebuild because imported usage has missing source files ({details}). \
Regular `llmusage sync` is safe: it marks missing source files for diagnostics but does not delete usage history. \
`llmusage sync --rebuild` first deletes rebuildable usage rows and cannot reconstruct records whose original source files are gone. \
Restore the source files and original discovery paths or pass --allow-lossy-rebuild to explicitly accept clearing unrebuildable history."
    )).into())
}

fn lossy_rebuild_risks(
    store: &Store,
    sources: &[SourceKind],
    contacted: &BTreeSet<String>,
    recent_cutoff_ms: Option<i64>,
) -> Result<Vec<crate::store::LossyRebuildRisk>> {
    let mut risks = Vec::new();
    for &source in sources {
        let risk = super::rebuild::local_risk(store, source, sources, recent_cutoff_ms)?;
        if risk.has_risk() {
            risks.push(risk);
        }
        for host in contacted
            .iter()
            .filter(|host| host.as_str() != LOCAL_HOST_ID)
        {
            let risk = store.source_files().lossy_rebuild_risk(source, host)?;
            if risk.has_risk() {
                risks.push(risk);
            }
        }
    }
    Ok(risks)
}

/// 仅当取消阻止了某台主机开始或完成导入时返回 true。
async fn import_registered_remotes(
    store: &Store,
    writer: &mut crate::store::SyncRunWriter,
    mut sender: Option<&mut mpsc::Sender<SyncEvent>>,
    cancel: &CancellationToken,
    remote_source: &dyn ShardSource,
    outcome: &mut RemoteRunOutcome,
    feedback: Option<NoticeSink<'_>>,
) -> Result<bool> {
    if outcome.targets.is_empty() || cancel.is_cancelled() {
        return Ok(!outcome.targets.is_empty());
    }
    let run_started_at = writer.run_started_at().to_string();
    for host in std::mem::take(&mut outcome.targets) {
        if cancel.is_cancelled() {
            return Ok(true);
        }
        emit_sync_event(
            sender.as_deref_mut(),
            SyncEvent::RemoteHostStarted {
                host_id: host.host_id.clone(),
                label: host.label.clone(),
            },
        )
        .await?;
        // A failed trailer does not roll back earlier shard commits.
        let mut retained_shards = 0;
        match RemoteImporter::import_for_job(
            &host,
            store,
            writer,
            remote_source,
            cancel,
            &mut retained_shards,
        ) {
            Err(_) if cancel.is_cancelled() => return Ok(true),
            Ok(imported) => {
                let imported = imported.outcome;
                for warning in &imported.warnings {
                    tracing::warn!(event_code = "sync.engine.15", skipped_lines = imported.skipped_lines, label = %host.label, host_id = %host.host_id, "{warning}");
                }
                sweep_imported_host(store, &host.host_id, &imported.sources, &run_started_at)?;
                outcome.contacted.insert(host.host_id.clone());
                emit_sync_event(
                    sender.as_deref_mut(),
                    SyncEvent::RemoteHostFinished {
                        host_id: host.host_id.clone(),
                        label: host.label.clone(),
                        stats: imported.sources,
                    },
                )
                .await?;
            }
            Err(err) => {
                let reason = err.error.to_string();
                notices::emit(
                    feedback,
                    RunNotice::RemoteSkipped {
                        retained_shards,
                        host_id: host.host_id.clone(),
                        facts: err.facts,
                        label: host.label.clone(),
                        detail: reason.clone(),
                    },
                );
                let _ = store.hosts().record_contact(&host.host_id, Some(&reason));
                outcome.skipped.insert(host.host_id.clone(), reason.clone());
                emit_sync_event(
                    sender.as_deref_mut(),
                    SyncEvent::RemoteHostSkipped {
                        host_id: host.host_id.clone(),
                        label: host.label.clone(),
                        reason,
                    },
                )
                .await?;
            }
        }
    }
    Ok(false)
}

fn sweep_imported_host(
    store: &Store,
    host_id: &str,
    sources: &[SourceSyncStats],
    run_started_at: &str,
) -> Result<()> {
    for stats in sources {
        if stats.last_error.is_some() {
            info!(event_code = "sync.engine.16", source = %stats.source,
                host_id,
                "source inventory incomplete; skipping missing sweep"
            );
            continue;
        }
        let swept = store
            .source_files()
            .sweep_missing(stats.source, host_id, run_started_at)?;
        if swept > 0 {
            info!(event_code = "sync.engine.17", source = %stats.source,
                host_id,
                swept,
                "标记 missing 文件完成"
            );
        }
    }
    Ok(())
}

async fn emit_sync_event(
    sender: Option<&mut mpsc::Sender<SyncEvent>>,
    event: SyncEvent,
) -> Result<()> {
    if let Some(sender) = sender {
        sender.send(event).await?;
    }
    Ok(())
}

fn format_lossy_rebuild_risks(risks: &[crate::store::LossyRebuildRisk]) -> String {
    risks
        .iter()
        .map(|risk| {
            format!(
                "{}: missing_files={} protected_events={}",
                risk.source, risk.missing_file_count, risk.protected_event_count
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn source_names(sources: &[SourceKind]) -> String {
    sources
        .iter()
        .map(|source| source.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn legacy_token_accounting_sources(store: &Store) -> Result<Vec<SourceKind>> {
    let parser_sources = registry::registered_parsers()
        .into_iter()
        .map(|parser| parser.source())
        .collect::<Vec<_>>();
    legacy_token_accounting_sources_for(store, &parser_sources)
}

fn legacy_token_accounting_sources_for(
    store: &Store,
    parser_sources: &[SourceKind],
) -> Result<Vec<SourceKind>> {
    let mut legacy_sources = Vec::new();
    for source in parser_sources {
        if store.has_legacy_token_accounting(*source)? {
            legacy_sources.push(*source);
        }
    }
    Ok(legacy_sources)
}

fn refuse_omp_before_pi_split_migration(
    store: &Store,
    parser_sources: &[SourceKind],
) -> Result<()> {
    let selecting_omp_without_pi =
        parser_sources.contains(&SourceKind::Omp) && !parser_sources.contains(&SourceKind::Pi);
    if selecting_omp_without_pi && store.has_legacy_token_accounting(SourceKind::Pi)? {
        return Err(SyncFailure::new(FailureKind::OmpBeforePiSplit, String::from(
            "Refusing `--source omp` because stored pi rows still use the pre-split token-accounting contract. If the old Pi rows include Oh My Pi files, review all inputs and run a full `llmusage sync --rebuild`. Otherwise run `llmusage sync --rebuild --source pi` first so those rows can migrate, then retry `llmusage sync --source omp`."
        )).into());
    }
    Ok(())
}

pub(crate) fn rebuild_sources(
    selected_source: Option<SourceKind>,
    parser_sources: &[SourceKind],
) -> Result<Vec<SourceKind>> {
    if let Some(source) = selected_source {
        if !parser_sources.contains(&source) {
            return Err(SyncFailure::new(FailureKind::UnsupportedRebuild { source }, format!(
                "Cannot rebuild source `{source}` because it has no passive parser; historical usage was preserved."
            )).into());
        }
        return Ok(vec![source]);
    }
    Ok(parser_sources.to_vec())
}

// 来源发现会读取进程环境，目录冲突检查还会解析未启用来源的根目录。
// 只给当前用例的子进程设置合成目录，避免与其他模块的环境修改相互影响。
#[cfg(test)]
pub(super) async fn isolated_sync_test(
    name: &str,
    check: impl Future<Output = anyhow::Result<()>>,
) -> anyhow::Result<()> {
    use anyhow::Context as _;
    use std::{env, process::Command};

    const CHILD: &str = "LLMUSAGE_ISOLATED_SYNC_TEST";
    const DONE: &str = "isolated sync assertions passed";
    if env::var(CHILD).as_deref() == Ok(name) {
        check.await?;
        println!("{DONE}");
        return Ok(());
    }

    let home = tempfile::tempdir()?;
    let root = home.path();
    anyhow::ensure!(
        !root.as_os_str().as_encoded_bytes().contains(&b','),
        "Cindy fixture path contains a comma"
    );
    let exe = env::current_exe().context("locating sync test binary")?;
    anyhow::ensure!(exe.is_file(), "missing sync test binary");
    let mut command = Command::new(exe);
    command
        .args(["--exact", name, "--nocapture"])
        .current_dir(root)
        .env_clear()
        .env(CHILD, name)
        .env("HOME", root)
        .env("USERPROFILE", root)
        .env("TMPDIR", root)
        .env("TMP", root)
        .env("TEMP", root)
        .env("LLMUSAGE_HOME", root.join("profile"))
        .env("LLMUSAGE_CINDY_SESSION_DIRS", root.join("cindy"))
        .env("LLMUSAGE_PRICING_REFRESH", "off");
    #[cfg(windows)]
    command.env(
        "SystemRoot",
        env::var_os("SystemRoot").context("missing SystemRoot")?,
    );
    let output = command
        .output()
        .with_context(|| format!("starting {name}"))?;
    // --exact 在用例改名后可能匹配零项，退出码不足以证明断言已运行。
    anyhow::ensure!(
        output.status.success() && String::from_utf8_lossy(&output.stdout).contains(DONE),
        "{name}: {output:?}"
    );
    Ok(())
}

#[cfg(test)]
mod presentation_tests {
    use super::*;
    use crate::{
        models::{UsageEvent, UsageTokens},
        remote::{MemoryShardSource, ShardRecord, encode_record},
        store::{Host, SyncShard},
    };
    use std::sync::Mutex;

    #[tokio::test]
    async fn cancelling_during_price_download_stops_before_parsing() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let app = AppContext::with_cli_home(Some(home.path().to_owned()))?;
        let store = Store::new(&app.paths)?;
        store.bootstrap()?;
        let cancel = CancellationToken::new();
        let trigger = cancel.clone();
        let options = SyncRunOptions {
            source: Some(SourceKind::Codex),
            pricing_fetcher: Some(crate::sync::pricing_refresh::mock_pricing_fetcher(
                move |_| {
                    let trigger = trigger.clone();
                    async move {
                        trigger.cancel();
                        std::future::pending().await
                    }
                },
            )),
            ..Default::default()
        };
        let result = tokio::time::timeout(
            Duration::from_secs(2),
            run_once_with_cancel(&app, &store, 0, &options, None, &cancel),
        )
        .await
        .expect("cancellation must interrupt the pending catalog fetch")?;
        assert!(cancel.is_cancelled());
        assert!(result.sources.is_empty());
        assert_eq!(result.total_inserted, 0);
        assert!(store.current_worker_lock()?.is_none());
        Ok(())
    }

    #[cfg(windows)]
    mod test_env {
        include!("../../tests/support/env.rs");
    }

    #[cfg(windows)]
    fn isolated_preview_env(home: &std::path::Path) -> test_env::ScopedEnv {
        // 即使来源未启用，目录冲突检查也会解析其默认根。
        let overrides = [
            "CODEX_HOME",
            "OPENCODE_HOME",
            "OPENCODE_DB",
            "PI_AGENT_DIR",
            "GEMINI_CLI_HOME",
            "GROK_HOME",
            "KIMI_CODE_HOME",
            "DSH_HOME",
            "ZCODE_HOME",
        ];
        let mut keys = vec![
            "HOME",
            "USERPROFILE",
            "LLMUSAGE_HOME",
            "LLMUSAGE_CINDY_SESSION_DIRS",
            "LLMUSAGE_PRICING_REFRESH",
        ];
        keys.extend(overrides);
        let env = test_env::ScopedEnv::capture(&keys);
        unsafe {
            for key in overrides {
                std::env::remove_var(key);
            }
            std::env::set_var("HOME", home);
            std::env::set_var("USERPROFILE", home);
            std::env::set_var("LLMUSAGE_HOME", home.join("profile"));
            std::env::set_var("LLMUSAGE_CINDY_SESSION_DIRS", home.join("cindy"));
            std::env::set_var("LLMUSAGE_PRICING_REFRESH", "off");
        }
        env
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn confirmed_directory_colliding_with_enabled_root_while_waiting_invalidates_preview()
    -> anyhow::Result<()> {
        use crate::sync::SyncPreview;
        use crate::testing::fixture_junction;
        use crate::{JobRegistry, JobStatus};
        use std::fs;

        let home = tempfile::tempdir()?;
        let _env = isolated_preview_env(home.path());
        let app = AppContext::with_cli_home(Some(home.path().join("profile")))?;
        let store = Store::new(&app.paths)?;
        store.bootstrap()?;
        let (alias, replacement) =
            seed_batch_inputs(home.path(), SourceKind::Claude, &app.paths.root_dir)?;
        let sessions = home.path().join("codex").join("sessions");
        fs::create_dir(&sessions)?;
        let jobs = JobRegistry::default();
        let preview = SyncPreview::load(&store)?;
        let lock = store.acquire_worker_lock_with(Duration::ZERO, HolderKind::Library)?;
        let (id, mut events) = preview.start(&jobs, &store)?;
        loop {
            let event = events.recv().await.expect("job must reach worker wait");
            if matches!(event, SyncEvent::LockWaiting { .. }) {
                break;
            }
        }
        fs::remove_dir(&alias)?;
        fixture_junction(&alias, &sessions)?;
        drop(lock);
        while let Some(event) = events.recv().await {
            assert!(!matches!(event, SyncEvent::SourceStarted { .. }));
        }
        let failed = jobs.snapshot(&id).unwrap();
        assert_eq!(failed.status, JobStatus::Failed);
        assert!(jobs.preview_invalidated(&id), "{:?}", failed.error);
        assert!(SyncPreview::load(&store).is_err());
        fs::remove_dir(&alias)?;
        fixture_junction(&alias, &replacement)?;
        let (retry, mut events) = SyncPreview::load(&store)?.start(&jobs, &store)?;
        while events.recv().await.is_some() {}
        assert_eq!(jobs.snapshot(&retry).unwrap().status, JobStatus::Completed);
        fs::remove_dir(alias)?;
        Ok(())
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn confirmed_directory_replaced_before_next_codex_batch_is_rejected_before_read()
    -> anyhow::Result<()> {
        check_replaced_directory(SwitchAt::CodexBatchLocked).await
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn confirmed_directory_replaced_between_batches_keeps_only_approved_usage()
    -> anyhow::Result<()> {
        check_replaced_directory(SwitchAt::FirstBatch).await
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn confirmed_directory_replaced_before_next_batch_is_rejected_before_read()
    -> anyhow::Result<()> {
        check_replaced_directory(SwitchAt::FirstBatchLocked).await
    }

    #[cfg(windows)]
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum SwitchAt {
        Pricing,
        EarlierParser,
        FirstBatch,
        FirstBatchLocked,
        CodexBatchLocked,
    }

    #[cfg(windows)]
    impl SwitchAt {
        fn after_first_batch(self) -> bool {
            matches!(
                self,
                Self::FirstBatch | Self::FirstBatchLocked | Self::CodexBatchLocked
            )
        }

        fn source(self) -> SourceKind {
            if self == Self::CodexBatchLocked {
                SourceKind::Codex
            } else {
                SourceKind::Claude
            }
        }
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn confirmed_directory_replaced_during_pricing_needs_new_consent() -> anyhow::Result<()> {
        check_replaced_directory(SwitchAt::Pricing).await
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn confirmed_directory_replaced_during_an_earlier_parser_needs_new_consent()
    -> anyhow::Result<()> {
        check_replaced_directory(SwitchAt::EarlierParser).await
    }

    #[cfg(windows)]
    fn seed_batch_inputs(
        home: &std::path::Path,
        source: SourceKind,
        profile: &std::path::Path,
    ) -> anyhow::Result<(std::path::PathBuf, std::path::PathBuf)> {
        use crate::testing::fixture_junction;
        use std::fs;

        let approved = home.join("approved");
        let replacement = home.join("replacement");
        let codex = home.join("codex");
        let claude = home.join("claude");
        fs::create_dir(&codex)?;
        let alias = if source == SourceKind::Codex {
            codex.join("sessions")
        } else {
            claude.clone()
        };
        for (root, project, tokens) in [
            (&approved, "a", 10),
            (&approved, "b", 20),
            (&replacement, "b", 100),
        ] {
            let dir = root.join(project);
            fs::create_dir_all(&dir)?;
            let usage = serde_json::json!({
                "input_tokens":tokens, "output_tokens":3, "total_tokens":tokens+3
            });
            let record = if source == SourceKind::Codex {
                serde_json::json!({
                    "timestamp":"2026-04-22T02:00:00Z",
                    "payload":{"type":"token_count","info":{"last_token_usage":usage}}
                })
            } else {
                serde_json::json!({
                    "uuid": project, "timestamp":"2026-04-22T02:00:00Z",
                    "message":{"model":"claude-sonnet-4","usage":usage}
                })
            };
            fs::write(dir.join("rollout-session.jsonl"), format!("{record}\n"))?;
        }
        fixture_junction(&alias, &approved)?;
        fs::write(
            profile.join("sync-policy.json"),
            serde_json::to_vec(&serde_json::json!({
                "version":1, "sync":{"parallelism":1}, "sources":{"enabled":["codex","claude"],"paths":{
                    "codex":{"folders":[codex]}, "claude":{"folders":[claude]}
                }}
            }))?,
        )?;
        Ok((alias, replacement))
    }

    #[cfg(windows)]
    async fn check_replaced_directory(switch: SwitchAt) -> anyhow::Result<()> {
        use crate::sync::{DefaultSyncExecutor, SyncExecutor, SyncPreview};
        use crate::testing::fixture_junction;
        use crate::{Dashboard, JobRegistry, JobStatus};
        use std::{fs, sync::Arc};

        struct InputFixture {
            switch: SwitchAt,
            replace: Arc<dyn Fn() + Send + Sync>,
        }

        impl SyncExecutor for InputFixture {
            fn run_once<'a>(
                &'a self,
                app: &'a AppContext,
                store: &'a Store,
                wait: u64,
                options: &'a SyncRunOptions,
                sender: Option<&'a mut mpsc::Sender<SyncEvent>>,
                cancel: &'a CancellationToken,
            ) -> crate::sync::executor::BoxFuture<'a, anyhow::Result<SyncSummary>> {
                let mut options = options.clone();
                let replace = (self.switch == SwitchAt::Pricing).then(|| self.replace.clone());
                options.pricing_fetcher = Some(crate::sync::pricing_refresh::mock_pricing_fetcher(
                    move |_| {
                        if let Some(replace) = &replace {
                            replace();
                        }
                        async { Err("offline fixture".into()) }
                    },
                ));
                Box::pin(async move {
                    // Interactive jobs run on a dedicated blocking worker. Install
                    // the thread-local observer where the writer actually runs.
                    let _hook = self.switch.after_first_batch().then(|| {
                        let replace = self.replace.clone();
                        let source = self.switch.source();
                        crate::store::set_after_commit_shard_hook(move |_, shard| {
                            if shard.source == source {
                                replace();
                            }
                        })
                    });
                    // The one-slot event channel holds Codex's start. Its
                    // completion waits for us before Claude can discover files.
                    let (mut tx, mut rx) = mpsc::channel(1);
                    let run = async {
                        let result = DefaultSyncExecutor
                            .run_once(app, store, wait, &options, Some(&mut tx), cancel)
                            .await;
                        drop(tx);
                        result
                    };
                    let forward = async {
                        while let Some(event) = rx.recv().await {
                            if self.switch == SwitchAt::EarlierParser
                                && matches!(
                                    event,
                                    SyncEvent::SourceStarted {
                                        source: SourceKind::Codex,
                                        ..
                                    }
                                )
                            {
                                (self.replace)();
                            }
                            if let Some(sender) = sender.as_deref() {
                                sender.send(event).await.unwrap();
                            }
                        }
                    };
                    tokio::join!(run, forward).0
                })
            }
        }

        let home = tempfile::tempdir()?;
        let _env = isolated_preview_env(home.path());
        let app = AppContext::with_cli_home(Some(home.path().join("profile")))?;
        let store = Store::new(&app.paths)?;
        store.bootstrap()?;
        let (alias, replacement) =
            seed_batch_inputs(home.path(), switch.source(), &app.paths.root_dir)?;
        // 若读取替换后的文件，共享冲突会先于写入守卫报错，任务就不会标记预览失效。
        let exclusive = if matches!(
            switch,
            SwitchAt::FirstBatchLocked | SwitchAt::CodexBatchLocked
        ) {
            use std::os::windows::fs::OpenOptionsExt;
            Some(
                fs::OpenOptions::new()
                    .read(true)
                    .share_mode(0)
                    .open(replacement.join("b/rollout-session.jsonl"))?,
            )
        } else {
            None
        };
        let link = alias.clone();
        let replace = Arc::new(move || {
            if link.canonicalize().unwrap() != replacement.canonicalize().unwrap() {
                fs::remove_dir(&link).unwrap();
                fixture_junction(&link, &replacement).unwrap();
            }
        });
        let jobs = JobRegistry::new(Arc::new(InputFixture { switch, replace }));
        let preview = SyncPreview::load(&store)?;
        let (first, mut events) = preview.start(&jobs, &store)?;
        while events.recv().await.is_some() {}
        let totals = || Dashboard::open(&store)?.statistics_summary(&Default::default());
        let saved = totals()?;
        let kept = i64::from(switch.after_first_batch());
        assert_eq!((saved.event_count, saved.total_tokens), (kept, kept * 13));
        let failed = jobs.snapshot(&first).unwrap();
        assert_eq!(failed.status, JobStatus::Failed);
        assert!(jobs.preview_invalidated(&first), "{:?}", failed.error);
        drop(exclusive);
        let cursors = store
            .cursors()
            .load_file_cursors(switch.source(), "local")?;
        assert_eq!(cursors.len() as i64, kept);
        if kept == 1 {
            let original = alias.join("a").join("rollout-session.jsonl");
            assert!(cursors.contains_key(original.to_str().unwrap()));
        }
        assert!(preview.start(&jobs, &store).is_err());

        let (retry, mut events) = SyncPreview::load(&store)?.start(&jobs, &store)?;
        while events.recv().await.is_some() {}
        assert_eq!(jobs.snapshot(&retry).unwrap().status, JobStatus::Completed);
        assert!(!jobs.preview_invalidated(&retry));
        assert!(jobs.preview_invalidated(&first));
        let saved = totals()?;
        assert_eq!(
            (saved.event_count, saved.total_tokens),
            (kept + 1, kept * 13 + 103)
        );
        fs::remove_dir(alias)?;
        Ok(())
    }

    fn host(id: &str, target: &str) -> Host {
        Host {
            host_id: id.into(),
            label: id.into(),
            transport: "ssh".into(),
            ssh_target: Some(target.into()),
            command: "unused".into(),
            added_at: "2026-08-20T00:00:00Z".into(),
            last_contacted_at: None,
            last_error: None,
            import_watermark: None,
        }
    }

    #[tokio::test]
    async fn remote_only_cancellation_requires_unfinished_import() -> anyhow::Result<()> {
        isolated_sync_test(
            "sync::engine::presentation_tests::remote_only_cancellation_requires_unfinished_import",
            check_remote_only_cancellation(),
        )
        .await
    }

    async fn check_remote_only_cancellation() -> anyhow::Result<()> {
        use crate::runtime::policy::{PolicyChange, SharedPolicy};
        use tracing_subscriber::layer::{Context, SubscriberExt};

        struct CancelAt(&'static str, CancellationToken);
        impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for CancelAt {
            fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
                if event.metadata().fields().field(self.0).is_some() {
                    self.1.cancel();
                }
            }
        }

        let fixture = crate::testing::Fixture::new()?;
        SharedPolicy::load(fixture.paths())?.save(&[PolicyChange::Enabled(Default::default())])?;
        let lock = fixture
            .store()
            .acquire_worker_lock_with(Duration::from_secs(1), HolderKind::Library)?;
        let store = lock.fenced_store();
        store.hosts().upsert(&host("devbox", "unused"))?;
        let source = MemoryShardSource {
            stdout: [
                ShardRecord::header(
                    "2026-08-20T02:00:00Z",
                    crate::remote::source_accounting_versions([SourceKind::Codex]),
                ),
                ShardRecord::Trailer {
                    sources: Vec::new(),
                    parse_issues: Default::default(),
                },
            ]
            .iter()
            .map(encode_record)
            .collect::<crate::error::Result<Vec<_>>>()?
            .join("\n"),
            stderr: String::new(),
            status: 0,
        };
        let provider_map = fixture.paths().root_dir.join("providers.jsonl");
        std::fs::write(&provider_map, "")?;
        let options = SyncRunOptions {
            provider_map: Some(provider_map),
            recent_days: Some(7),
            pricing_fetcher: Some(crate::sync::pricing_refresh::mock_pricing_fetcher(
                |_| async { Err("offline".into()) },
            )),
            ..Default::default()
        };

        // 同一远端分别在导入前、末台完成且 writer 收尾后收到取消。
        for (field, interrupted) in [("driver_ms", true), ("stored_query_ms", false)] {
            let cancel = CancellationToken::new();
            let subscriber = tracing_subscriber::registry().with(CancelAt(field, cancel.clone()));
            let _guard = tracing::subscriber::set_default(subscriber);
            let notices = Mutex::new(Vec::new());
            let (mut tx, mut rx) = mpsc::channel(16);
            run_once_locked_with_remote_source(
                &store,
                0,
                &options,
                Some(&mut tx),
                &cancel,
                &source,
                Some(&|notice| notices.lock().unwrap().push(notice)),
            )
            .await?;
            assert!(cancel.is_cancelled(), "{field}");
            let mut finished = false;
            while let Ok(event) = rx.try_recv() {
                finished |= matches!(event, SyncEvent::RemoteHostFinished { .. });
            }
            assert_eq!(finished, !interrupted, "{field}");
            let notices = notices.into_inner().unwrap();
            if interrupted {
                assert!(matches!(notices.as_slice(), [RunNotice::Cancelled]));
            } else {
                assert!(notices.is_empty(), "{notices:?}");
            }
        }
        Ok(())
    }

    #[tokio::test]
    async fn shared_policy_queued_job_cannot_contact_new_or_replaced_ssh_registrations()
    -> anyhow::Result<()> {
        use crate::runtime::policy::{PolicyChange, SharedPolicy};
        use crate::{JobRegistry, JobStatus, SyncOptions};
        struct SimulatedRemote(MemoryShardSource);
        impl crate::sync::executor::SyncExecutor for SimulatedRemote {
            fn run_once<'a>(
                &'a self,
                _app: &'a AppContext,
                store: &'a Store,
                wait: u64,
                options: &'a SyncRunOptions,
                sender: Option<&'a mut mpsc::Sender<SyncEvent>>,
                cancel: &'a CancellationToken,
            ) -> crate::sync::executor::BoxFuture<'a, anyhow::Result<SyncSummary>> {
                Box::pin(run_once_locked_with_remote_source(
                    store, wait, options, sender, cancel, &self.0, None,
                ))
            }
        }
        let registry = JobRegistry::new(std::sync::Arc::new(SimulatedRemote(MemoryShardSource {
            stdout: String::new(),
            stderr: String::new(),
            status: 1,
        })));
        for existing in [false, true] {
            let temp = tempfile::tempdir()?;
            let app = AppContext::with_cli_home(Some(temp.path().join("home")))?;
            let store = Store::new(&app.paths)?;
            store.bootstrap()?;
            SharedPolicy::load(&app.paths)?.save(&[PolicyChange::Enabled(Default::default())])?;
            let lock =
                store.acquire_worker_lock_with(Duration::from_secs(1), HolderKind::Library)?;
            if existing {
                lock.fenced_store().hosts().upsert(&host("kept", "same"))?;
                lock.fenced_store().hosts().upsert(&host("other", "old"))?;
            }
            let (id, mut events) = registry.try_start(&store, SyncOptions::default())?;
            loop {
                let event = events.recv().await.expect("job must reach worker wait");
                if matches!(event, SyncEvent::LockWaiting { .. }) {
                    break;
                }
            }
            lock.fenced_store().hosts().upsert(&host("new", "added"))?;
            lock.fenced_store()
                .hosts()
                .upsert(&host("other", "changed"))?;
            drop(lock);
            let mut seen = Vec::new();
            while let Some(event) = events.recv().await {
                if let SyncEvent::RemoteHostStarted { host_id, .. } = event {
                    seen.push(host_id);
                }
            }
            assert_eq!(registry.snapshot(&id).unwrap().status, JobStatus::Completed);
            assert_eq!(seen, if existing { vec!["kept"] } else { vec![] });
        }
        Ok(())
    }

    #[tokio::test]
    async fn remote_skip_facts_preserve_events_contacts_partial_commits_and_watermarks()
    -> anyhow::Result<()> {
        let header = ShardRecord::header(
            "2026-08-20T02:00:00Z",
            crate::remote::source_accounting_versions([SourceKind::Codex]),
        );
        let mut shard = SyncShard::new(SourceKind::Codex);
        shard.events.push(UsageEvent {
            event_key: "codex:partial:1".into(),
            source: SourceKind::Codex,
            provider_label: String::new(),
            model: "gpt-5".into(),
            event_at: "2026-08-20T00:00:00Z".into(),
            hour_start: "2026-08-20T00:00:00Z".into(),
            tokens: UsageTokens {
                input_tokens: 1,
                cache_read_tokens: 0,
                cache_creation_tokens: 0,
                output_tokens: 1,
                reasoning_output_tokens: 0,
                total_tokens: 2,
            },
            project: None,
            session: None,
            source_cost: None,
        });
        let shard = ShardRecord::Shard { shard };
        let trailer = ShardRecord::Trailer {
            sources: Vec::new(),
            parse_issues: Default::default(),
        };
        for (records, expected_rows, succeeds) in [
            (Vec::new(), 0, false),
            (vec![trailer.clone()], 0, false),
            (vec![header.clone(), shard.clone()], 1, false),
            (
                vec![header.clone(), shard.clone(), trailer.clone()],
                1,
                true,
            ),
        ] {
            let mut baseline = Vec::new();
            for enabled in [false, true] {
                let temp = tempfile::TempDir::new()?;
                let app = AppContext::with_cli_home(Some(temp.path().join("home")))?;
                let store = Store::new(&app.paths)?;
                let lock =
                    store.acquire_worker_lock_with(Duration::from_secs(1), HolderKind::Library)?;
                let store = lock.fenced_store();
                store.bootstrap()?;
                store.hosts().upsert(&Host {
                    host_id: "devbox".into(),
                    label: "My host".into(),
                    transport: "ssh".into(),
                    ssh_target: Some("unused".into()),
                    command: "unused".into(),
                    added_at: "2026-08-20T00:00:00Z".into(),
                    last_contacted_at: None,
                    last_error: None,
                    import_watermark: None,
                })?;
                let source = MemoryShardSource {
                    stdout: records
                        .iter()
                        .map(encode_record)
                        .collect::<crate::error::Result<Vec<_>>>()?
                        .join("\n"),
                    stderr: "EXTERNAL_DETAIL".into(),
                    status: if succeeds { 0 } else { 1 },
                };
                let notices = Mutex::new(Vec::new());
                let feedback = |notice| notices.lock().unwrap().push(notice);
                let (mut tx, mut rx) = mpsc::channel(16);
                let mut writer = store.begin_sync_run()?;
                let mut outcome = RemoteRunOutcome {
                    targets: store
                        .hosts()
                        .list()?
                        .into_iter()
                        .filter(|host| host.transport == "ssh")
                        .collect(),
                    contacted: BTreeSet::new(),
                    skipped: BTreeMap::new(),
                };
                import_registered_remotes(
                    &store,
                    &mut writer,
                    Some(&mut tx),
                    &CancellationToken::new(),
                    &source,
                    &mut outcome,
                    enabled.then_some(&feedback as NoticeSink<'_>),
                )
                .await?;
                drop(tx);
                let mut events = Vec::new();
                while let Some(event) = rx.recv().await {
                    events.push(event);
                }
                let host = store.hosts().get_by_label("My host")?.unwrap();
                let rows: i64 = store.open_connection()?.query_row(
                    "SELECT COUNT(*) FROM usage_event",
                    [],
                    |row| row.get(0),
                )?;
                assert_eq!(rows, expected_rows);
                assert_eq!(outcome.contacted.contains("devbox"), succeeds);
                if !succeeds {
                    assert!(host.import_watermark.is_none());
                    assert_eq!(outcome.skipped.get("devbox"), host.last_error.as_ref());
                    assert_eq!(
                        store.token_accounting_version_for_host("devbox", SourceKind::Codex)?,
                        None
                    );
                    if enabled {
                        let notices = notices.lock().unwrap();
                        assert_eq!(notices.len(), 1);
                        let RunNotice::RemoteSkipped {
                            retained_shards,
                            host_id,
                            detail,
                            facts,
                            ..
                        } = &notices[0]
                        else {
                            panic!("remote notice")
                        };
                        assert_eq!(host_id, "devbox");
                        assert_eq!(*retained_shards, expected_rows as usize);
                        assert_eq!(Some(detail), host.last_error.as_ref());
                        assert!(facts.is_some());
                    }
                } else {
                    assert_eq!(
                        host.import_watermark.as_deref(),
                        Some("2026-08-20T00:00:00Z")
                    );
                    assert!(host.last_error.is_none());
                }
                baseline.push((
                    events,
                    rows,
                    host.last_error,
                    host.import_watermark,
                    outcome.contacted,
                    outcome.skipped,
                ));
            }
            assert_eq!(baseline[0], baseline[1]);
        }
        Ok(())
    }
}
