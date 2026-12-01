use crate::common::i18n::{
    commands::{message, platform_action, status_label},
    text,
};
use std::collections::{BTreeMap, HashMap};

use anyhow::Result;
use serde::Serialize;

use crate::{
    app::AppContext,
    domain::{
        platform_monitor::{self, ParserSupportStatus, PlatformProbe},
        source_descriptor::{SourceDescriptor, UsageQuality},
    },
    models::{ParseIssues, SourceKind},
    query::{Dashboard, QueryFilter, SourceBreakdown},
    registry,
    store::{Host, LOCAL_HOST_ID, Store, expected_token_accounting_version},
};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SourceCapabilityStatus {
    pub source: SourceKind,
    pub stable_id: &'static str,
    pub display_name: &'static str,
    pub status: &'static str,
    pub quality: &'static str,
    pub total_tokens: i64,
    pub last_event_at: Option<String>,
    pub token_accounting_version: Option<u32>,
    pub legacy_token_accounting: bool,
    pub token_accounting_warning: Option<String>,
    /// `current`, `legacy`, `unversioned`, or `unknown`.
    pub accounting: &'static str,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct PlatformMonitorStatus {
    pub platform_id: &'static str,
    pub display_name: &'static str,
    pub source: Option<SourceKind>,
    pub probe_status: &'static str,
    pub parser_status: &'static str,
    pub quality: Option<&'static str>,
    pub privacy: &'static str,
    pub roots_checked: usize,
    pub roots_detected: usize,
    pub artifact_patterns: &'static [&'static str],
    pub detail: String,
    pub next_action: &'static str,
}

pub async fn run(app: &AppContext) -> Result<()> {
    let store = Store::new(&app.paths)?;
    store.require_initialized()?;
    let dashboard = Dashboard::open(&store)?;
    let platform_statuses = build_platform_monitor_statuses_with_facts();
    let hosts = store.hosts().list()?;

    println!("{}", message!(SourceStatusTitle));
    for host in &hosts {
        println!(
            "{}",
            message!(
                HostStatus,
                host.label,
                status_label(host_lifecycle_status(host))
            )
        );
        let sources = dashboard.source_breakdown(&QueryFilter {
            host_id: Some(host.host_id.clone()),
            ..Default::default()
        })?;
        let mut capability_statuses = build_source_capability_statuses(&sources);
        apply_token_accounting_statuses_for_host(&store, &host.host_id, &mut capability_statuses)?;
        let parse_issues = store
            .sync_status()
            .load_source_sync_statuses(&host.host_id)?
            .into_iter()
            .map(|status| (status.source, status.parse_issues))
            .collect::<BTreeMap<_, _>>();
        let issues = store.sync_status().load_source_issues(&host.host_id)?;
        let basenames = crate::commands::sync_summary::sample_basenames(
            &store,
            &host.host_id,
            parse_issues
                .keys()
                .filter_map(|source| SourceKind::parse_id(source)),
        );
        print_human_statuses_for_host(
            &store,
            &host.host_id,
            &capability_statuses,
            &[],
            &parse_issues,
            &issues,
            &basenames,
        )?;
    }
    print_platform_monitor_statuses(&platform_statuses);
    Ok(())
}

pub fn build_source_capability_statuses(
    sources: &[SourceBreakdown],
) -> Vec<SourceCapabilityStatus> {
    let usage = sources
        .iter()
        .filter_map(|source| {
            SourceKind::parse_id(&source.source).map(|kind| (kind, source.clone()))
        })
        .collect::<BTreeMap<_, _>>();

    registry::registered_source_descriptors()
        .iter()
        .map(|descriptor| {
            let source_usage = usage.get(&descriptor.kind);
            source_status_from_parts(descriptor, source_usage)
        })
        .collect()
}

pub fn build_platform_monitor_statuses() -> Vec<PlatformMonitorStatus> {
    platform_monitor::probe_registered_platforms()
        .into_iter()
        .map(platform_monitor_status_from_probe)
        .collect()
}

pub(crate) fn build_platform_monitor_statuses_with_facts()
-> Vec<(PlatformMonitorStatus, platform_monitor::PlatformProbeFact)> {
    platform_monitor::probe_registered_platforms_with_facts()
        .into_iter()
        .map(|(probe, fact)| (platform_monitor_status_from_probe(probe), fact))
        .collect()
}

pub(crate) fn print_platform_monitor_statuses(
    statuses: &[(PlatformMonitorStatus, platform_monitor::PlatformProbeFact)],
) {
    for (platform, fact) in statuses {
        let detail = if fact.input_restricted {
            message!(PlatformInputRestricted, fact.labels)
        } else if platform.probe_status == "detected" {
            message!(PlatformDetected, fact.labels)
        } else {
            message!(PlatformUndetected, fact.labels)
        };
        print_platform_status(platform, &detail);
    }
}

pub fn apply_token_accounting_statuses(
    store: &Store,
    statuses: &mut [SourceCapabilityStatus],
) -> Result<()> {
    apply_token_accounting_statuses_for_host(store, LOCAL_HOST_ID, statuses)
}

pub fn apply_token_accounting_statuses_for_host(
    store: &Store,
    host_id: &str,
    statuses: &mut [SourceCapabilityStatus],
) -> Result<()> {
    for status in statuses {
        if !registry::source_descriptor(status.source)
            .is_some_and(|descriptor| descriptor.capabilities.parser)
        {
            continue;
        }
        status.token_accounting_warning = None;
        if host_id == LOCAL_HOST_ID {
            status.token_accounting_version = store.token_accounting_version(status.source)?;
            status.legacy_token_accounting = store.has_legacy_token_accounting(status.source)?;
            if status.legacy_token_accounting {
                status.token_accounting_warning = Some(
                    crate::store::SyncStatusStore::legacy_repair_warning(status.source),
                );
            }
            status.accounting = local_accounting_label(status);
        } else {
            status.token_accounting_version =
                store.token_accounting_version_for_host(host_id, status.source)?;
            let expected = expected_token_accounting_version(status.source);
            match status.token_accounting_version {
                Some(version) if version == expected => {
                    status.legacy_token_accounting = false;
                    status.token_accounting_warning = None;
                    status.accounting = "current";
                }
                Some(_) => {
                    status.legacy_token_accounting = true;
                    status.token_accounting_warning = Some(format!(
                        "remote host {host_id} source {} token accounting is not current; a full restore is required",
                        status.source.as_str()
                    ));
                    status.accounting = "legacy";
                }
                None => {
                    status.legacy_token_accounting = false;
                    status.token_accounting_warning = None;
                    status.accounting = "unknown";
                }
            }
        }
        if status.source == SourceKind::Antigravity
            && let Some(retained) = store.retained_antigravity_history_warning(host_id)?
        {
            status.token_accounting_warning = Some(match status.token_accounting_warning.take() {
                Some(warning) => format!("{warning} {retained}"),
                None => retained,
            });
        }
    }
    Ok(())
}

fn local_accounting_label(status: &SourceCapabilityStatus) -> &'static str {
    if status.legacy_token_accounting {
        "legacy"
    } else if status.token_accounting_version.is_some() {
        "current"
    } else {
        "unversioned"
    }
}

pub fn print_human_statuses(
    capability_statuses: &[SourceCapabilityStatus],
    platform_statuses: &[PlatformMonitorStatus],
    parse_issues_by_source: &BTreeMap<String, ParseIssues>,
) {
    print_human_statuses_with_diagnostics(
        capability_statuses,
        platform_statuses,
        parse_issues_by_source,
        &Default::default(),
        &Default::default(),
    );
}

pub(crate) fn print_human_statuses_for_host(
    store: &Store,
    host: &str,
    capability_statuses: &[SourceCapabilityStatus],
    platform_statuses: &[PlatformMonitorStatus],
    parse_issues: &BTreeMap<String, ParseIssues>,
    source_issues: &crate::domain::source_diagnostics::SourceIssues,
    basenames: &HashMap<String, String>,
) -> Result<()> {
    let retained = if capability_statuses
        .iter()
        .any(|status| status.source == SourceKind::Antigravity)
    {
        store.retained_antigravity_history_count(host)?
    } else {
        0
    };
    print_human_statuses_with_context(
        capability_statuses,
        platform_statuses,
        parse_issues,
        source_issues,
        basenames,
        Some((host, retained)),
    );
    Ok(())
}

fn print_human_statuses_with_diagnostics(
    capability_statuses: &[SourceCapabilityStatus],
    platform_statuses: &[PlatformMonitorStatus],
    parse_issues_by_source: &BTreeMap<String, ParseIssues>,
    source_issues: &crate::domain::source_diagnostics::SourceIssues,
    basenames: &HashMap<String, String>,
) {
    print_human_statuses_with_context(
        capability_statuses,
        platform_statuses,
        parse_issues_by_source,
        source_issues,
        basenames,
        None,
    );
}

fn print_human_statuses_with_context(
    capability_statuses: &[SourceCapabilityStatus],
    platform_statuses: &[PlatformMonitorStatus],
    parse_issues_by_source: &BTreeMap<String, ParseIssues>,
    source_issues: &crate::domain::source_diagnostics::SourceIssues,
    basenames: &HashMap<String, String>,
    context: Option<(&str, i64)>,
) {
    for status in capability_statuses {
        println!(
            "{}",
            message!(
                SourceStatus,
                status.source,
                status_label(status.status),
                status_label(status.quality),
                status.total_tokens,
                status
                    .last_event_at
                    .as_deref()
                    .unwrap_or(text("never", "从未")),
                status_label(status.accounting),
                source_detail(status)
            )
        );
        if let Some((host, retained)) = context {
            if status.legacy_token_accounting {
                let warning = if host == LOCAL_HOST_ID {
                    message!(LegacySkipped, status.source)
                } else {
                    message!(RemoteAccounting, host, status.source)
                };
                println!("{}", message!(StatusWarning, warning));
            }
            if status.source == SourceKind::Antigravity && retained > 0 {
                println!(
                    "{}",
                    message!(StatusWarning, message!(RetainedHooks, retained))
                );
            }
        } else if let Some(warning) = &status.token_accounting_warning {
            println!("{}", message!(OriginalWarning, warning));
        }
        if let Some(issues) = parse_issues_by_source.get(status.source.as_str()) {
            for line in parse_issue_status_lines_with_basenames(issues, basenames) {
                println!("{line}");
            }
        }
        if let Some(issues) = source_issues.get(&status.source) {
            for issue in issues {
                for line in super::sync_summary::notice_lines(
                    &crate::sync::notices::RunNotice::SourceIssue {
                        source: status.source,
                        issue: issue.clone(),
                    },
                    false,
                ) {
                    println!("{line}");
                }
            }
        }
    }
    for platform in platform_statuses {
        let detail = if crate::common::i18n::current() == crate::common::i18n::Language::English {
            platform.detail.clone()
        } else {
            format!(
                "{}：{}",
                text("Original detail", "原始详情"),
                platform.detail
            )
        };
        print_platform_status(platform, &detail);
    }
}

fn source_detail(status: &SourceCapabilityStatus) -> String {
    if crate::common::i18n::current() == crate::common::i18n::Language::English {
        return status.detail.clone();
    }
    match status.status {
        "historical_only" => message!(SourceHistorical),
        "passive_ready" | "passive_no_data"
            if matches!(
                status.source,
                SourceKind::Antigravity | SourceKind::AntigravityIde
            ) =>
        {
            message!(SourceNative)
        }
        "passive_ready" | "passive_no_data" => message!(SourcePassive),
        _ => format!("原始详情：{}", status.detail),
    }
}

fn print_platform_status(platform: &PlatformMonitorStatus, detail: &str) {
    println!(
        "{}",
        message!(
            PlatformStatus,
            platform.platform_id,
            status_label(platform.probe_status),
            status_label(platform.parser_status),
            status_label(platform.quality.unwrap_or("unavailable")),
            platform.roots_detected,
            platform.roots_checked,
            status_label(platform.privacy),
            detail,
            platform_action(platform.platform_id, platform.next_action)
        )
    );
}

/// Read-only host lifecycle for `source-status`. `live` is a sync-event
/// signal only and is never returned here.
pub fn host_lifecycle_status(host: &Host) -> &'static str {
    match (
        host.last_contacted_at.as_deref(),
        host.last_error.as_deref(),
    ) {
        (None, _) => "never_contacted",
        (_, Some(error)) if !error.is_empty() => "unreachable",
        _ => "idle",
    }
}

#[cfg(test)]
fn parse_issue_status_lines(issues: &ParseIssues) -> Vec<String> {
    parse_issue_status_lines_with_basenames(issues, &HashMap::new())
}

fn parse_issue_status_lines_with_basenames(
    issues: &ParseIssues,
    basenames: &HashMap<String, String>,
) -> Vec<String> {
    super::sync_summary::parse_issue_lines(
        &crate::parsers::SourceSyncStats {
            parse_issues: issues.clone(),
            ..Default::default()
        },
        false,
        basenames,
    )
}

fn platform_monitor_status_from_probe(probe: PlatformProbe) -> PlatformMonitorStatus {
    PlatformMonitorStatus {
        platform_id: probe.platform_id,
        display_name: probe.display_name,
        source: probe.source_kind,
        probe_status: probe.status.as_str(),
        parser_status: parser_status_label(probe.parser_status),
        quality: probe.quality,
        privacy: probe.privacy,
        roots_checked: probe.roots_checked,
        roots_detected: probe.roots_detected,
        artifact_patterns: probe.artifact_patterns,
        detail: probe.detail,
        next_action: probe.next_action,
    }
}

fn source_status_from_parts(
    descriptor: &SourceDescriptor,
    usage: Option<&SourceBreakdown>,
) -> SourceCapabilityStatus {
    let has_data = usage.is_some_and(|usage| usage.event_count > 0 || usage.total_tokens > 0);
    let status = if !descriptor.capabilities.parser {
        "historical_only"
    } else if has_data {
        "passive_ready"
    } else {
        "passive_no_data"
    };
    let quality = quality_label(descriptor.quality);
    let total_tokens = usage.map(|usage| usage.total_tokens).unwrap_or_default();
    let last_event_at = usage.and_then(|usage| usage.last_event_at.clone());
    let detail = if descriptor.capabilities.parser
        && matches!(
            descriptor.kind,
            SourceKind::Antigravity | SourceKind::AntigravityIde
        ) {
        "passive native SQLite usage reader; encrypted .pb artifacts and unverified legacy roots are unsupported".to_string()
    } else if descriptor.capabilities.parser {
        "passive local artifact reader".to_string()
    } else {
        "historical usage is retained; no passive reader is available".to_string()
    };

    SourceCapabilityStatus {
        source: descriptor.kind,
        stable_id: descriptor.stable_id,
        display_name: descriptor.display_name,
        status,
        quality,
        total_tokens,
        last_event_at,
        token_accounting_version: None,
        legacy_token_accounting: false,
        token_accounting_warning: None,
        accounting: "unversioned",
        detail,
    }
}

fn quality_label(quality: UsageQuality) -> &'static str {
    match quality {
        UsageQuality::Precise => "precise",
        UsageQuality::TotalOnly => "total_only",
        UsageQuality::Estimated => "estimated",
    }
}

fn parser_status_label(status: ParserSupportStatus) -> &'static str {
    status.as_str()
}

#[cfg(test)]
mod tests {
    use crate::{
        domain::platform_monitor::{
            ParserSupportStatus, PlatformProbe, PlatformProbeStatus, registered_platform_monitors,
        },
        domain::source_descriptor::{
            PrivacyClass, SourceCapabilities, SourceDescriptor, UsageQuality,
        },
        models::{ParseIssueKind, ParseIssueSample, ParseIssues, SourceKind},
        query::SourceBreakdown,
    };

    use super::{
        host_lifecycle_status, parse_issue_status_lines, platform_monitor_status_from_probe,
        source_status_from_parts,
    };
    use crate::store::Host;
    use std::collections::BTreeMap;

    const TEST_DESCRIPTOR: SourceDescriptor = SourceDescriptor {
        kind: SourceKind::Codex,
        stable_id: "codex",
        aliases: &[],
        display_name: "Codex",
        capabilities: SourceCapabilities {
            parser: true,
            passive_probe: false,
        },
        quality: UsageQuality::Precise,
        privacy: PrivacyClass::LocalArtifacts,
    };

    fn sample_host(last_contacted_at: Option<&str>, last_error: Option<&str>) -> Host {
        Host {
            host_id: "devbox".to_string(),
            label: "devbox".to_string(),
            transport: "ssh".to_string(),
            ssh_target: Some("me@devbox".to_string()),
            command: "llmusage".to_string(),
            added_at: "2026-08-20T00:00:00Z".to_string(),
            last_contacted_at: last_contacted_at.map(str::to_string),
            last_error: last_error.map(str::to_string),
            import_watermark: None,
        }
    }

    #[test]
    fn host_lifecycle_status_is_idle_unreachable_or_never_contacted() {
        assert_eq!(
            host_lifecycle_status(&sample_host(None, None)),
            "never_contacted"
        );
        assert_eq!(
            host_lifecycle_status(&sample_host(
                Some("2026-08-20T01:00:00Z"),
                Some("ssh timed out")
            )),
            "unreachable"
        );
        assert_eq!(
            host_lifecycle_status(&sample_host(Some("2026-08-20T01:00:00Z"), None)),
            "idle"
        );
        for host in [
            sample_host(None, None),
            sample_host(Some("2026-08-20T01:00:00Z"), Some("ssh timed out")),
            sample_host(Some("2026-08-20T01:00:00Z"), None),
        ] {
            assert_ne!(host_lifecycle_status(&host), "live");
        }
    }

    #[test]
    fn status_reports_passive_no_data_without_history() {
        let status = source_status_from_parts(&TEST_DESCRIPTOR, None);

        assert_eq!(status.status, "passive_no_data");
        assert_eq!(status.quality, "precise");
    }

    #[test]
    fn status_reports_passive_ready_when_data_exists() {
        let usage = SourceBreakdown {
            source: "codex".to_string(),
            total_tokens: 42,
            last_event_at: Some("2026-05-28T00:00:00Z".to_string()),
            event_count: 1,
        };

        let status = source_status_from_parts(&TEST_DESCRIPTOR, Some(&usage));

        assert_eq!(status.status, "passive_ready");
        assert_eq!(status.total_tokens, 42);
    }

    #[test]
    fn antigravity_cli_history_does_not_mark_ide_ready() {
        let statuses = super::build_source_capability_statuses(&[SourceBreakdown {
            source: "antigravity".to_string(),
            total_tokens: 42,
            last_event_at: Some("2026-09-19T00:00:00Z".to_string()),
            event_count: 1,
        }]);
        let cli = statuses
            .iter()
            .find(|s| s.source == SourceKind::Antigravity)
            .unwrap();
        let ide = statuses
            .iter()
            .find(|s| s.source == SourceKind::AntigravityIde)
            .unwrap();
        assert_eq!(cli.status, "passive_ready");
        assert_eq!(cli.display_name, "Antigravity CLI");
        assert_eq!(ide.status, "passive_no_data");
        assert_eq!(ide.display_name, "Antigravity IDE");
        assert_eq!(ide.total_tokens, 0);
        assert!(ide.detail.contains(".pb"));
        assert!(ide.detail.contains("unsupported"));
    }

    #[test]
    fn antigravity_current_marker_still_discloses_retained_hook_history() -> anyhow::Result<()> {
        let fixture = crate::testing::Fixture::new()?;
        fixture.seed_event(crate::testing::SeedEvent {
            event_key: "hook-history",
            source: "antigravity",
            source_path_hash: None,
            ..Default::default()
        })?;
        let store = fixture.store();
        store.mark_current_token_accounting(SourceKind::Antigravity)?;
        let mut statuses = super::build_source_capability_statuses(&[]);
        super::apply_token_accounting_statuses(store, &mut statuses)?;
        let cli = statuses
            .iter()
            .find(|s| s.source == SourceKind::Antigravity)
            .unwrap();
        assert_eq!(cli.accounting, "current");
        assert!(!cli.legacy_token_accounting);
        let warning = cli
            .token_accounting_warning
            .clone()
            .expect("retained history warning");
        assert!(warning.contains("1"));
        assert!(warning.contains("hook"));
        super::apply_token_accounting_statuses(store, &mut statuses)?;
        let cli = statuses
            .iter()
            .find(|s| s.source == SourceKind::Antigravity)
            .unwrap();
        assert_eq!(
            cli.token_accounting_warning.as_deref(),
            Some(warning.as_str())
        );
        let ide = statuses
            .iter()
            .find(|s| s.source == SourceKind::AntigravityIde)
            .unwrap();
        assert!(ide.token_accounting_warning.is_none());
        Ok(())
    }

    #[test]
    fn parserless_antigravity_is_historical_only() {
        let descriptor = SourceDescriptor {
            kind: SourceKind::Antigravity,
            stable_id: "antigravity",
            aliases: &[],
            display_name: "Antigravity",
            capabilities: SourceCapabilities {
                parser: false,
                passive_probe: false,
            },
            quality: UsageQuality::TotalOnly,
            privacy: PrivacyClass::LocalArtifacts,
        };

        let status = source_status_from_parts(&descriptor, None);

        assert_eq!(status.status, "historical_only");
    }

    #[test]
    fn platform_status_keeps_monitor_only_platform_out_of_source_kind() {
        let gemini = registered_platform_monitors()
            .iter()
            .find(|descriptor| descriptor.platform_id == "gemini")
            .expect("gemini monitor should exist");
        let probe = PlatformProbe {
            platform_id: gemini.platform_id,
            display_name: gemini.display_name,
            source_kind: gemini.source_kind,
            status: PlatformProbeStatus::Unavailable,
            parser_status: ParserSupportStatus::BlockedNoSamples,
            quality: None,
            privacy: "local_artifacts",
            roots_checked: 1,
            roots_detected: 0,
            artifact_patterns: gemini.artifact_patterns,
            detail: "no candidate roots detected".to_string(),
            next_action: gemini.next_action,
        };

        let status = platform_monitor_status_from_probe(probe);

        assert_eq!(status.platform_id, "gemini");
        assert_eq!(status.source, None);
        assert_eq!(status.probe_status, "unavailable");
        assert_eq!(status.parser_status, "blocked_no_samples");
    }

    #[test]
    fn parse_issue_summary_is_emitted_for_any_nonzero_class() {
        let mut issues = BTreeMap::new();
        issues.insert(
            "codex".to_string(),
            ParseIssues {
                skipped_lines: 3,
                accounting_anomaly_lines: 1,
                ..ParseIssues::default()
            },
        );
        let status = source_status_from_parts(&TEST_DESCRIPTOR, None);
        let mut output = Vec::new();
        {
            // Capture by formatting the same helper the printer uses.
            let summary = issues
                .get(status.source.as_str())
                .and_then(ParseIssues::summary_text);
            output.push(summary);
        }
        assert_eq!(output[0].as_deref(), Some("skipped=3 accounting=1"));
        assert!(ParseIssues::default().summary_text().is_none());
    }

    #[test]
    fn parse_issue_status_prints_reason_without_at_zero() {
        let issues = ParseIssues {
            skipped_lines: 1,
            samples: vec![ParseIssueSample {
                source: SourceKind::Zcode,
                path_hash: "zcode-hash".to_string(),
                offset: 0,
                kind: ParseIssueKind::Skipped,
                reason: "zcode_unfinished:error:invalid_request".to_string(),
            }],
            ..ParseIssues::default()
        };
        let lines = parse_issue_status_lines(&issues);
        assert_eq!(lines[0], "  Information: skipped=1");
        assert_eq!(
            lines[2],
            "    skipped zcode_unfinished:error:invalid_request [location unavailable]"
        );
        assert!(lines.iter().all(|line| !line.contains("@0")));
        assert!(lines.iter().all(|line| !line.contains("zcode-hash")));
    }
}
