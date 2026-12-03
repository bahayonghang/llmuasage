use std::sync::OnceLock;

use axum::{
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};

pub(crate) struct WebAsset {
    pub(crate) path: &'static str,
    pub(crate) content_type: &'static str,
    pub(crate) body: &'static str,
    /// 首次响应时按内容计算的 ETag（FNV-1a 64-bit 十六进制），之后复用。
    etag: OnceLock<String>,
}

impl WebAsset {
    fn etag(&self) -> &str {
        self.etag.get_or_init(|| {
            let mut hash = 0xcbf29ce484222325_u64;
            for &byte in self.body.as_bytes() {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x100000001b3);
            }
            format!("\"{hash:016x}\"")
        })
    }

    pub(crate) fn as_response(&self, headers: &HeaderMap) -> Response {
        let etag = self.etag();
        if if_none_match_matches(headers, etag) {
            return (
                StatusCode::NOT_MODIFIED,
                [(header::CACHE_CONTROL, "no-cache"), (header::ETAG, etag)],
            )
                .into_response();
        }
        (
            [
                (header::CONTENT_TYPE, self.content_type),
                (header::CACHE_CONTROL, "no-cache"),
                (header::ETAG, etag),
            ],
            self.body,
        )
            .into_response()
    }
}

fn if_none_match_matches(headers: &HeaderMap, etag: &str) -> bool {
    let Some(value) = headers.get(header::IF_NONE_MATCH) else {
        return false;
    };
    let Ok(value) = value.to_str() else {
        return false;
    };
    value.split(',').any(|candidate| {
        let candidate = candidate.trim();
        candidate == "*" || candidate.strip_prefix("W/").unwrap_or(candidate) == etag
    })
}

pub(crate) fn asset_manifest() -> &'static [WebAsset] {
    &ASSET_MANIFEST
}

pub(crate) fn find_asset(path: &str) -> Option<&'static WebAsset> {
    ASSET_MANIFEST.iter().find(|asset| asset.path == path)
}

static ASSET_MANIFEST: [WebAsset; 56] = [
    WebAsset {
        path: "statistics.css",
        content_type: "text/css; charset=utf-8",
        body: include_str!("statistics.css"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "render/statistics.js",
        content_type: "text/javascript; charset=utf-8",
        body: include_str!("render/statistics.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "base.css",
        content_type: "text/css; charset=utf-8",
        body: include_str!("base.css"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "layout.css",
        content_type: "text/css; charset=utf-8",
        body: include_str!("layout.css"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "components.css",
        content_type: "text/css; charset=utf-8",
        body: include_str!("components.css"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "charts.css",
        content_type: "text/css; charset=utf-8",
        body: include_str!("charts.css"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "records.css",
        content_type: "text/css; charset=utf-8",
        body: include_str!("records.css"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "app.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("app.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "load-state.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("load-state.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "copy.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("copy.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "i18n.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("i18n.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "theme.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("theme.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "runtime.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("runtime.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "data.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("data.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "data/fetch.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("data/fetch.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "data/format.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("data/format.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "data/derive.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("data/derive.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "data/render-key.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("data/render-key.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "data/source-catalog.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("data/source-catalog.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "render/hero.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("render/hero.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "render/overview.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("render/overview.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "render/summary-cards.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("render/summary-cards.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "render/calendar-heatmap.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("render/calendar-heatmap.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "render/trends-daily.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("render/trends-daily.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "render/recent-sessions.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("render/recent-sessions.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "render/session-analysis.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("render/session-analysis.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "render/top-sessions.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("render/top-sessions.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "render/logs-viewer.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("render/logs-viewer.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "render/records.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("render/records.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "render/hour-of-week.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("render/hour-of-week.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "csv-export.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("csv-export.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "render/sync-command-center.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("render/sync-command-center.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "render/trends.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("render/trends.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "render/models.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("render/models.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "render/sources.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("render/sources.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "render/hosts.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("render/hosts.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "render/projects.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("render/projects.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "render/behavior.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("render/behavior.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "render/explorer.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("render/explorer.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "render/costs.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("render/costs.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "render/insights.js",
        content_type: "application/javascript; charset=utf-8",
        body: include_str!("render/insights.js"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "agent-logos/codex.svg",
        content_type: "image/svg+xml",
        body: include_str!("agent-logos/codex.svg"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "agent-logos/claude.svg",
        content_type: "image/svg+xml",
        body: include_str!("agent-logos/claude.svg"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "agent-logos/opencode.svg",
        content_type: "image/svg+xml",
        body: include_str!("agent-logos/opencode.svg"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "agent-logos/antigravity.svg",
        content_type: "image/svg+xml",
        body: include_str!("agent-logos/antigravity.svg"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "agent-logos/antigravity_ide.svg",
        content_type: "image/svg+xml",
        body: include_str!("agent-logos/antigravity.svg"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "agent-logos/antigravity_app.svg",
        content_type: "image/svg+xml",
        body: include_str!("agent-logos/antigravity.svg"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "agent-logos/kimi_code.svg",
        content_type: "image/svg+xml",
        body: include_str!("agent-logos/kimi_code.svg"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "agent-logos/pi.svg",
        content_type: "image/svg+xml",
        body: include_str!("agent-logos/pi.svg"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "agent-logos/omp.svg",
        content_type: "image/svg+xml",
        body: include_str!("agent-logos/omp.svg"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "agent-logos/cindy.svg",
        content_type: "image/svg+xml",
        body: include_str!("agent-logos/cindy.svg"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "agent-logos/grok.svg",
        content_type: "image/svg+xml",
        body: include_str!("agent-logos/grok.svg"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "agent-logos/zcode.svg",
        content_type: "image/svg+xml",
        body: include_str!("agent-logos/zcode.svg"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "agent-logos/deepseek_harness.svg",
        content_type: "image/svg+xml",
        body: include_str!("agent-logos/deepseek_harness.svg"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "agent-logos/fallback.svg",
        content_type: "image/svg+xml",
        body: include_str!("agent-logos/fallback.svg"),
        etag: OnceLock::new(),
    },
    WebAsset {
        path: "favicon.svg",
        content_type: "image/svg+xml",
        body: include_str!("favicon.svg"),
        etag: OnceLock::new(),
    },
];
