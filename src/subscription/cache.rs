use std::ops::RangeInclusive;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use super::{QuotaAccess, QuotaPresentationHints, UsageFetchReport, access::LABELS};
use crate::runtime::policy::PROVIDERS;

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(super) struct Stamp {
    pub fetched_at: u64,
    pub revision: u64,
    pub started_ns: u64,
}

impl Stamp {
    fn valid(self, revision: u64, times: &RangeInclusive<u64>) -> bool {
        self.revision == revision
            && times.contains(&self.fetched_at)
            // Legacy snapshots use zero. A corrupt order marker must never
            // reserve a provider indefinitely, even during a forced refresh.
            && self.started_ns / 1_000_000_000 <= self.fetched_at
            && self.started_ns <= started_ns()
    }
}

pub(super) fn fresh_window(ttl: u32) -> RangeInclusive<u64> {
    let now = unix_now();
    now.saturating_sub(u64::from(ttl)).max(1)..=now
}

pub(super) struct Reading {
    pub stamp: Stamp,
    pub report: UsageFetchReport,
    pub hints: QuotaPresentationHints,
    pub cached: bool,
}

pub(super) type Readings = [Option<Reading>; 4];

/// Keep the original top-level fields for old readers. Only the new reader
/// understands separate provider times and permission revisions.
#[derive(serde::Serialize, serde::Deserialize)]
struct CacheDocument {
    fetched_at: u64,
    report: UsageFetchReport,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    presentation: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    providers: Option<std::collections::BTreeMap<String, Stamp>>,
}

impl CacheDocument {
    fn read(path: &Path) -> Option<Self> {
        if crate::integrations::snapshot_pending(path).ok()? {
            return None;
        }
        let document: Self = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
        if document.fetched_at == 0 || document.fetched_at > unix_now() {
            return None;
        }
        if let Some(stamps) = &document.providers
            && (stamps.keys().any(|k| !PROVIDERS.contains(&k.as_str()))
                || stamps.values().map(|s| s.fetched_at).min() != Some(document.fetched_at))
        {
            return None;
        }
        Some(document)
    }

    fn hints(&self) -> QuotaPresentationHints {
        self.presentation
            .as_ref()
            .and_then(|v| serde_json::from_value::<QuotaPresentationHints>(v.clone()).ok())
            .filter(|h| h.matches(&self.report))
            .unwrap_or_default()
    }
}

pub(super) fn load(path: Option<&Path>, access: QuotaAccess) -> Readings {
    load_in(path, access, fresh_window(access.ttl))
}

pub(super) fn load_for_merge(path: Option<&Path>, access: QuotaAccess) -> Readings {
    // 过期只影响展示，不能让迟到的请求覆盖另一端更晚发起的查询。
    load_in(path, access, 1..=unix_now())
}

fn load_in(path: Option<&Path>, access: QuotaAccess, times: RangeInclusive<u64>) -> Readings {
    let Some(doc) = path.and_then(CacheDocument::read) else {
        return Default::default();
    };
    let hints = doc.hints();
    let valid = hints.matches(&doc.report);
    // Preserve older standalone library snapshots with custom provider labels
    // only when there are no policy restrictions.
    let standalone = path.is_some_and(|p| !p.ends_with("subscription-usage.json"))
        && doc.providers.is_none()
        && access.enabled == [true; 4]
        && access.revisions == [0; 4];
    std::array::from_fn(|i| {
        if !access.enabled[i] {
            return None;
        }
        let stamp = match &doc.providers {
            Some(records) => *records.get(PROVIDERS[i])?,
            None => Stamp {
                fetched_at: doc.fetched_at,
                revision: 0,
                started_ns: 0,
            },
        };
        if !stamp.valid(access.revisions[i], &times) {
            return None;
        }
        let matches =
            |name: &str| name == LABELS[i] || (standalone && i == 0 && !LABELS.contains(&name));
        let mut report = UsageFetchReport::default();
        let mut part = QuotaPresentationHints::default();
        for (j, output) in doc.report.outputs.iter().enumerate() {
            if matches(&output.provider) {
                report.outputs.push(output.clone());
                if valid {
                    part.metrics.push(hints.metrics[j].clone());
                }
            }
        }
        for (j, diagnostic) in doc.report.diagnostics.iter().enumerate() {
            if matches(&diagnostic.provider) {
                report.diagnostics.push(diagnostic.clone());
                if valid {
                    part.diagnostics.push(hints.diagnostics[j].clone());
                }
            }
        }
        if valid {
            part.bind(&report);
        }
        Some(Reading {
            stamp,
            report,
            hints: part,
            cached: true,
        })
    })
}

pub(super) fn combine(rows: &Readings) -> (UsageFetchReport, QuotaPresentationHints) {
    let mut report = UsageFetchReport::default();
    let mut hints = QuotaPresentationHints::default();
    let mut has_hints = false;
    for row in rows.iter().flatten() {
        report.extend(row.report.clone());
        if row.hints.matches(&row.report) {
            has_hints = true;
            hints.metrics.extend(row.hints.metrics.clone());
            hints.diagnostics.extend(row.hints.diagnostics.clone());
        } else {
            hints.metrics.resize(report.outputs.len(), None);
            hints.diagnostics.resize(report.diagnostics.len(), None);
        }
    }
    if has_hints {
        hints.bind(&report);
    } else {
        hints = QuotaPresentationHints::default();
    }
    (report, hints)
}

pub(super) fn save(path: &Path, rows: &Readings, cancelled: impl FnOnce() -> bool) {
    let Some(fetched_at) = rows.iter().flatten().map(|row| row.stamp.fetched_at).min() else {
        return;
    };
    let (report, hints) = combine(rows);
    let document = CacheDocument {
        fetched_at,
        presentation: hints
            .matches(&report)
            .then(|| serde_json::to_value(hints).ok())
            .flatten(),
        report,
        providers: Some(
            PROVIDERS
                .into_iter()
                .zip(rows)
                .filter_map(|(id, row)| Some((id.to_owned(), row.as_ref()?.stamp)))
                .collect(),
        ),
    };
    if let Ok(bytes) = serde_json::to_vec(&document) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let existed = path.exists();
        if !cancelled() {
            let _ = crate::integrations::replace_snapshot(path, &bytes, existed);
        }
    }
}

#[cfg(any(feature = "testing", test))]
pub(super) use crate::testing::QUOTA_CLOCK as CLOCK;

pub(super) fn started_ns() -> u64 {
    #[cfg(any(feature = "testing", test))]
    if let Some(t) = CLOCK.get() {
        return t.saturating_mul(1_000_000_000);
    }
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .try_into()
        .unwrap_or(u64::MAX)
}

pub(super) fn unix_now() -> u64 {
    #[cfg(any(feature = "testing", test))]
    if let Some(t) = CLOCK.get() {
        return t;
    }
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subscription::types::{UsageFetchDiagnostic, UsageOutput};

    #[test]
    fn expired_cache_is_ignored() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("cache.json");
        let document = CacheDocument {
            fetched_at: 1,
            presentation: None,
            providers: None,
            report: UsageFetchReport {
                outputs: vec![UsageOutput {
                    provider: "Claude".into(),
                    account: None,
                    credential_source: None,
                    plan: None,
                    email: None,
                    metrics: Vec::new(),
                }],
                diagnostics: vec![UsageFetchDiagnostic::error("Claude", "old")],
            },
        };
        std::fs::write(&path, serde_json::to_string(&document).expect("json")).expect("write");
        let access = QuotaAccess::load(&crate::AppPaths::with_root(dir.path().to_owned()).unwrap());
        assert!(load(Some(&path), access).iter().all(Option::is_none));
    }

    #[test]
    fn fresh_cache_round_trips() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("cache.json");
        let report = UsageFetchReport::default();
        let rows = std::array::from_fn(|_| {
            Some(Reading {
                stamp: Stamp {
                    fetched_at: unix_now(),
                    revision: 0,
                    started_ns: started_ns(),
                },
                report: report.clone(),
                hints: QuotaPresentationHints::default(),
                cached: false,
            })
        });
        save(&path, &rows, || false);
        assert_eq!(CacheDocument::read(&path).unwrap().report, report);
    }
}
