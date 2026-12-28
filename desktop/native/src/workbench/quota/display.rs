use chrono::{DateTime, NaiveDateTime, Utc};
use llmusage::subscription::{DiagnosticHint, MetricHint, RemainingHint, UsageMetric, WindowHint};

use crate::prefs::Preferences;

fn missing(p: Preferences) -> &'static str {
    p.tr("未提供", "Not reported")
}

// Provider fields (including cached labels) are untrusted. The dedicated
// disclosure is the only place where an address can enter a GPUI element.
fn public(value: &str) -> bool {
    !value.is_empty() && !value.contains('@') && !value.chars().any(char::is_control)
}

pub(super) fn label(value: &str, p: Preferences) -> &str {
    let value = value.trim();
    if public(value) { value } else { missing(p) }
}

pub(super) fn reset(value: Option<&str>, p: Preferences) -> String {
    let Some(value) = value.map(str::trim).filter(|s| public(s)) else {
        return missing(p).into();
    };
    let instant = DateTime::parse_from_rfc3339(value)
        .or_else(|_| DateTime::parse_from_rfc2822(value))
        .or_else(|_| DateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%.f%z"))
        .or_else(|_| DateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S%.f %z"));
    if let Ok(time) = instant {
        return time
            .with_timezone(&Utc)
            .format("%Y-%m-%d %H:%M:%S%.f UTC")
            .to_string();
    }
    let (wall, utc) = match value
        .strip_suffix(" UTC")
        .or_else(|| value.strip_suffix(" GMT"))
    {
        Some(time) => (time, true),
        None => (value, false),
    };
    for format in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(time) = NaiveDateTime::parse_from_str(wall, format) {
            return if utc {
                time.format("%Y-%m-%d %H:%M:%S%.f UTC").to_string()
            } else {
                format!("{wall} ({})", p.tr("未注明时区", "time zone unspecified"))
            };
        }
    }
    missing(p).into()
}

pub(super) fn window(metric: &UsageMetric, hint: Option<&MetricHint>, p: Preferences) -> String {
    let Some(hint) = hint else {
        return label(&metric.label, p).into();
    };
    let name = match hint.window {
        WindowHint::Session => p.tr("会话", "Session").into(),
        WindowHint::Weekly | WindowHint::Seconds(604800) => p.tr("每周", "Weekly").into(),
        WindowHint::Opus => "Opus".into(),
        WindowHint::Frequent => p.tr("高频", "Frequent").into(),
        WindowHint::Occasional => p.tr("低频", "Occasional").into(),
        WindowHint::Seconds(s) if s % 86400 == 0 => format!("{}{}", s / 86400, p.tr("天", "d")),
        WindowHint::Seconds(s) if s % 3600 == 0 => format!("{}{}", s / 3600, p.tr("小时", "h")),
        WindowHint::Seconds(s) => format!("{s}{}", p.tr("秒", "s")),
        _ => return label(&metric.label, p).into(),
    };
    if let Some(prefix) = &hint.prefix
        && public(prefix)
    {
        format!("{prefix} {name}")
    } else {
        name
    }
}

pub(super) fn remaining(metric: &UsageMetric, hint: Option<&MetricHint>, p: Preferences) -> String {
    match hint.and_then(|h| h.remaining.as_ref()) {
        Some(RemainingHint::Unknown) => missing(p).into(),
        Some(RemainingHint::Integer { remaining, limit }) => format!("{remaining} / {limit}"),
        Some(RemainingHint::Rounded { remaining, limit }) => format!("{remaining} / {limit}"),
        _ => {
            if let Some(value) = metric
                .remaining_label
                .as_deref()
                .map(str::trim)
                .filter(|s| public(s))
            {
                return value.into();
            }
            let percent = metric.remaining_percent;
            if percent > 0. && percent < 0.01 {
                "<0.01%".into()
            } else if percent < 100. && percent > 99.99 {
                ">99.99%".into()
            } else {
                format!(
                    "{}%",
                    format!("{percent:.2}")
                        .trim_end_matches('0')
                        .trim_end_matches('.')
                )
            }
        }
    }
}

pub(super) fn failure(hint: Option<&DiagnosticHint>, p: Preferences) -> String {
    match hint {
        Some(DiagnosticHint::Http { status }) => {
            let message = if *status == 429 {
                p.tr("请求受限，请稍后重试。", "Rate limited. Try again later.")
            } else if matches!(status, 401 | 403) {
                p.tr(
                    "登录已失效，请在服务商客户端重新登录。",
                    "Sign in again in the provider's CLI.",
                )
            } else {
                p.tr("请求失败", "Request failed")
            };
            return format!("{message} (HTTP {status})");
        }
        Some(DiagnosticHint::Timeout) => p.tr("请求超时", "Request timed out"),
        Some(
            DiagnosticHint::MissingCredentials
            | DiagnosticHint::MissingOauth
            | DiagnosticHint::MissingToken
            | DiagnosticHint::InvalidAuthObject,
        ) => p.tr(
            "未找到可用凭据，请先登录。",
            "No valid credentials. Sign in first.",
        ),
        Some(DiagnosticHint::CredentialsModified) => p.tr(
            "读取期间凭据已更改。",
            "Credentials changed during the request.",
        ),
        Some(DiagnosticHint::NoUsage) => p.tr(
            "未返回用量或有效订阅。",
            "No usage or active subscription reported.",
        ),
        _ => p.tr("无法读取额度", "Quota unavailable"),
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_instants_cross_days_but_wall_times_never_inherit_the_machine_zone() {
        let zh = Preferences::default();
        let en = Preferences {
            english: true,
            ..zh
        };
        for offset in ["+08:00", "+0800"] {
            let time = format!("2026-12-02T02:00:00{offset}");
            assert_eq!(reset(Some(&time), zh), "2026-12-01 18:00:00 UTC");
        }
        assert_eq!(
            reset(Some("2026-12-02T06:00:00"), en),
            "2026-12-02T06:00:00 (time zone unspecified)"
        );
        assert_eq!(
            reset(Some("2026-12-02 06:00:00"), zh),
            "2026-12-02 06:00:00 (未注明时区)"
        );
        assert_eq!(reset(None, zh), "未提供");
        assert_eq!(reset(Some("invalid@example.invalid"), en), "Not reported");
    }

    #[test]
    fn quota_failures_distinguish_login_expiry_limits_and_missing_usage() {
        use DiagnosticHint::{Http, MissingCredentials, NoUsage, Timeout};
        for english in [false, true] {
            let p = Preferences {
                english,
                ..Default::default()
            };
            for (hint, visible) in [
                (MissingCredentials, p.tr("请先登录", "Sign in first")),
                (Http { status: 401 }, p.tr("登录已失效", "Sign in again")),
                (Http { status: 403 }, p.tr("登录已失效", "Sign in again")),
                (Http { status: 429 }, p.tr("请求受限", "Rate limited")),
                (Http { status: 503 }, p.tr("请求失败", "Request failed")),
                (Timeout, p.tr("请求超时", "Request timed out")),
                (NoUsage, p.tr("未返回用量", "No usage")),
            ] {
                assert!(failure(Some(&hint), p).contains(visible));
            }
            assert_eq!(failure(None, p), p.tr("无法读取额度", "Quota unavailable"));
        }
    }

    #[test]
    fn untrusted_labels_do_not_reveal_addresses_or_remove_units() {
        let zh = Preferences::default();
        let mut metric = UsageMetric {
            label: "Weekly".into(),
            used_percent: 100.,
            remaining_percent: 0.,
            remaining_label: Some("0 credits".into()),
            resets_at: None,
        };
        assert_eq!(remaining(&metric, None, zh), "0 credits");
        metric.remaining_label = None;
        assert_eq!(remaining(&metric, None, zh), "0%");
        metric.remaining_percent = 0.01;
        assert_eq!(remaining(&metric, None, zh), "0.01%");
        metric.remaining_label = Some("quota user@example.invalid".into());
        assert_eq!(remaining(&metric, None, zh), "0.01%");
        assert_eq!(label("user@example.invalid", zh), "未提供");
    }
}
