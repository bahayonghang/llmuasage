"""Predeclared measurements. Timing predicates refer to displayed client frames."""
from hashlib import sha256
import json

SAMPLES = 20
WINDOW = [1280, 800]
# Eligibility is fixed before timing. Only a single direct public read on the
# original high-volume profile can win. Composite callers are protected too.
ELIGIBLE = ("rust.summary", "rust.trend", "rust.models", "rust.duration", "rust.explorer")
READS = {
    "rust.summary": "Dashboard::statistics_summary",
    "rust.trend": "Dashboard::statistics_distribution(Tokens)",
    "rust.models": "Dashboard::model_breakdown (all output fields)",
    "rust.duration": "Dashboard::ranked_sessions(Duration, 10)",
    "rust.explorer": "Dashboard::explorer_with_coverage(default, by source)",
    "rust.options": "source_options + model_breakdown + host_breakdown + project_breakdown",
    "rust.costs": "cost_breakdown + statistics_summary per visible source/model, first six",
    "rust.records": "record_logs first 20 then second 20 by cursor",
    "rust.activity": "activity_breakdown",
}
START = "correlated input delivered to the window"
STOPS = {
    "feedback_ms": "first displayed frame acknowledging that input",
    "content_ms": "first displayed frame with correct latest content",
    "query_ms": "begin shared read to correct result returned to caller",
    "layout_paint_ms": "begin layout of result to paint complete",
    "present_ms": "paint complete to displayed client frame",
}
BUDGET = {"min_valid": SAMPLES, "p95": "ceil(0.95*n)", "feedback_ms": 100,
          "hotspot_ratio": 0.85, "other_ratio": 1.05, "other_floor_ms": 5,
          "private_ratio": 1.05, "idle_seconds": 60, "max_extra_presents": 1}


def fingerprint(obj):
    return sha256(json.dumps(obj, ensure_ascii=False, allow_nan=False, sort_keys=True,
                             separators=(",", ":")).encode()).hexdigest()


def windows_for(profile, expected):
    totals, facts = expected["all"], expected["facts"]
    options = {"models": facts["models"], "projects": facts["projects"]}
    added = {"events_added": 32768, "tokens_added": 425984}
    # Sync browsing selects a historical custom end date before the sync input.
    # The all-time result after publishing is independently checked on completion.
    assertions = {
        "cold.overview": ("First correct all-time overview, UTC", totals),
        "overview.trend": ("Complete trend including rankings for the same launch", totals),
        "filter.open": ("Open the unfiltered selection list", options),
        "filter.type": ("Search models to one exact matching name", facts["needle"]),
        "filter.clear": ("Clear search and restore full list", options),
        "records.next": ("Advance to the second page of 20 events", facts["pages"][1]),
        "records.prev": ("Return to first page in original order", facts["pages"][0]),
        "sessions.duration": ("Sort top 10 by duration then session ID", facts["duration"]),
        "status.costs": ("First visible source/model costs with pricing coverage", facts["costs"]),
        "range.burst": ("Apply 7d, 30d, all in succession. Only all may win", totals),
        "sync.browse": ("Browse committed data during active nonempty passive import",
                        expected.get("before_sync")),
        "sync.finish": ("Terminal publication after nonempty passive import", added),
        "behavior.activity": ("No synthetic behavior turns, show insufficient evidence", 0),
        "usage.explorer": ("Show attributed cost by source and pricing coverage", totals),
        "quota.offline": ("No login in isolated home, no live provider requests", 0),
        "settings.open": ("Open independent settings at defaults", ["zh", "dark", "refresh off"]),
        "idle": ("Unobscured, stable, no refresh, jobs, timers, input or UIA polls", totals),
    }
    result = {}
    for name, (assertion, reference) in assertions.items():
        start = START
        metrics = list(STOPS)
        if name in ("cold.overview", "overview.trend"):
            start = "new process creation"
            metrics.remove("feedback_ms")
        if name in ("filter.type", "filter.clear", "settings.open", "quota.offline"):
            metrics.remove("query_ms")
        if name == "idle":
            start = "stable window after five seconds"
            metrics = ["idle_s", "extra_presents", "peak_bytes", "cpu_ms"]
        result[name] = {"start": start, "assertion": assertion, "reference": reference,
                        "metrics": metrics, "oracle": fingerprint([profile, name, assertion, reference]),
                        "candidate_only": name == "settings.open"}
    return result


def first_migration():
    assertion = "First creation through v0 migrations to empty overview, no previous DB"
    return {"startup.migrate": {"start": "new process creation", "assertion": assertion,
            "reference": 0, "oracle": fingerprint(["fresh", assertion]),
            "metrics": ["migration_ms", "content_ms", "layout_paint_ms", "present_ms"],
            "candidate_only": False}}


def window_oracle(fixtures, profile, scenario):
    manifest = json.loads((fixtures / "manifest.json").read_bytes())
    return manifest["window"][profile][scenario]["oracle"]
