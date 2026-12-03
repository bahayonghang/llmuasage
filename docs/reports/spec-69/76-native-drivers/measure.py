"""Measure trusted clicks and actual IPC in the baseline or candidate Windows client."""
from collections import Counter
from math import ceil
import json
import sys

from host import arguments, open_host, requests, save_json, settled


def measure(page, selector, expected, description, round_no=None):
    settled(page)
    index = len(requests(page))
    page.evaluate("""({selector, expected}) => {
      const result = window.__operation = {};
      const text = el => el?.textContent.trim().replace(/ Token$/, '');
      document.addEventListener('click', event => {
        const button = event.target.closest(selector);
        if (!button) throw new Error('unexpected click target');
        Object.assign(result, {click:performance.now(), trusted:event.isTrusted});
        function frame() {
          const now = performance.now();
          if (result.feedback_ms == null && (button.getAttribute('aria-pressed') === 'true'
              || button.getAttribute('aria-current'))) {
            result.feedback_ms = now - result.click;
          }
          const content = document.querySelector(expected.selector);
          const visible = content && content.getClientRects().length > 0 &&
            getComputedStyle(content).visibility !== 'hidden';
          const found = visible && (expected.attribute ? content.getAttribute(expected.attribute) : text(content));
          const panel = expected.panel && document.querySelector(expected.panel);
          const rect = (panel || content)?.getBoundingClientRect();
          if (result.ready_ms == null && found === expected.value &&
              (!expected.hash || expected.hash === location.hash) && (!expected.panel || (panel && text(panel) === expected.panel_value)) &&
              rect?.bottom > 0 && rect?.top < innerHeight) {
            result.ready_ms = now - result.click;
            result.observed = found;
            result.visible = panel ? text(panel) : found;
          }
          if ((result.ready_ms == null || result.feedback_ms == null) && now-result.click < 20000)
            requestAnimationFrame(frame);
        }
        requestAnimationFrame(frame);
      }, {capture:true, once:true});
    }""", {"selector":selector, "expected":expected})
    page.locator(selector).first.click()
    try:
        page.wait_for_function("__operation.ready_ms != null && __operation.feedback_ms != null", timeout=20000)
    except Exception:
        print(description, expected, page.url, page.evaluate("__operation"), page.locator("main").inner_text()[:170], flush=True)
        raise
    settled(page)
    result = page.evaluate("__operation")
    assert result["trusted"] and result["observed"] == expected["value"]
    return {"action":description, "round":round_no, "expected":expected["value"], **result, "ipc":requests(page, index)}


def summarize(samples):
    def p95(values):
        return round(sorted(values)[ceil(.95*len(values))-1], 2) if values else None
    calls = [r for sample in samples for r in sample["ipc"]]
    core = [c for c in calls if c["name"] in ("dashboard_interactive","statistics_summary")]
    return {"core_ipc_samples":len(core), "core_ipc_p95_ms":p95([c["end_ms"]-c["start_ms"] for c in core]),
            "max_core_json_bytes":max((c["response_bytes"] for c in core),default=None), "samples":len(samples), "feedback_p95_ms":p95([s["feedback_ms"] for s in samples]),
            "correct_p95_ms":p95([s["ready_ms"] for s in samples]), "ipc_calls":len(calls),
            "ipc_p95_ms":p95([c["end_ms"]-c["start_ms"] for c in calls]),
            "request_bytes":sum(c["request_bytes"] for c in calls), "response_bytes":sum(c["response_bytes"] for c in calls),
            "commands":dict(Counter(c["name"] for c in calls))}


def benchmark(args, page, metadata):
    old = args.mode == "baseline"
    totals = json.loads((args.package / "fixture.json").read_text("utf8"))["oracle"]
    total_selector = "#overview .kpi-value" if old else "#overview-total"
    page.wait_for_function("s=>document.querySelector(s)?.textContent.trim().replace(/ Token$/, '')==='528,240'", arg=total_selector)
    def total(preset):
        return {"selector":total_selector, "value":f"{totals[preset]['result']['total_tokens']:,}"}
    def preset(name, number):
        return measure(page, f'[data-testid="range-{name}"]', total(name), name, number)
    rows = []
    records_id = "logs" if old else "records"
    row = {"selector":'[data-testid^="logs-row-"]', "attribute":"data-testid",
           "value":"logs-row-opencode:range-fixture:59:23:15", "hash":"#"+records_id}
    if not old:
        row.update(panel=".record-subtotals dd", panel_value="528,240")
    # No session filter is present on either visit.
    for label in ("first", *(["hot"]*5)):
        rows.append(measure(page, f'[data-testid="nav-{records_id}"]', row, label+"-records"))
        rows.append(measure(page, '[data-testid="nav-overview"]', {**total("all"),"hash":"#overview"}, label+"-overview"))
    if not old:
        session = {"selector":"[data-session-kpi=tokens] dd", "value":"528,240", "hash":"#sessions"}
        for label in ("first", *(["hot"]*5)):
            rows.append(measure(page, '[data-testid="nav-sessions"]', session, label+"-sessions"))
            rows.append(measure(page, '[data-testid="nav-overview"]', {**total("all"),"hash":"#overview"}, label+"-from-sessions"))
    sequence = ["7d","30d","all"] + (["1d"] if old else ["today","rolling24h"])
    for n in range(6):
        for name in sequence:
            rows.append(preset(name,n))  # round 0 is the warm-up on this build.
    for r in rows:
        if not old:
            assert not any("quota" in cmd["name"] for cmd in r["ipc"]), r
    summaries = {"comparable_ranges":summarize([r for r in rows if r["round"] and r["action"] in ("7d","30d","all")])}
    for name in sequence:
        summaries[name] = summarize([r for r in rows if r["round"] and r["action"] == name])
    for r in rows:
        if r["round"] is None and r["action"] not in summaries:
            summaries[r["action"]] = summarize([s for s in rows if s["action"] == r["action"]])
    return {"mode":args.mode, "runtime":metadata, "sequence":sequence, "summaries":summaries, "samples":rows}


if __name__ == "__main__":
    args = arguments(__doc__)
    if args.mode == "interaction":
        sys.exit("Use interaction.py for the 96-event exercise")
    with open_host(args) as (page, _, __, metadata):
        save_json(args.output / ("76-native-" + args.mode + "-perf.json"), benchmark(args, page, metadata))
