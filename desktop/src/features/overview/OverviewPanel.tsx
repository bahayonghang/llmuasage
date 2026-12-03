import type { Copy } from "../../app/i18n";
import type { FilterDto, HomeOverviewSummary, OverviewPayload, SecondarySectionStatus } from "../../app/types";
import { SummaryCards } from "./SummaryCards";

function formatNumber(value: number): string {
  return new Intl.NumberFormat().format(value);
}

function formatUsd(value: number): string {
  return `$${value.toFixed(2)}`;
}

export function OverviewPanel({
  overview,
  period,
  copy,
  summaryStatus = "loading",
  summary = null,
  summaryReason,
}: {
  overview: OverviewPayload;
  period: FilterDto;
  copy: Copy;
  summaryStatus?: SecondarySectionStatus;
  summary?: HomeOverviewSummary | null;
  summaryReason?: string;
}) {
  const { since, until } = period;
  let periodLabel = copy.rangeAll;
  if (period.range === "rolling24h" && period.as_of) {
    const end = new Date(period.as_of);
    const start = new Date(end.valueOf() - 86400000);
    const format = new Intl.DateTimeFormat(undefined, { timeZone: period.timezone || undefined, dateStyle: "short", timeStyle: "medium" });
    periodLabel = [copy.rangeRolling, format.formatRange(start, end)].join(" · ");
    if (since && since === until) periodLabel += " · " + since;
  } else if (since && until) periodLabel = since === until ? since : [since, until].join(" – ");
  else if (since) periodLabel = copy.since + " " + since;
  else if (until) periodLabel = copy.until + " " + until;
  return (
    <section id="overview" className="block" data-testid="overview-panel">
      <div className="hero" data-testid="hero">
        <div>
          <h1 className="hero-title">
            {copy.heroTitle}
          </h1>
          <p className="muted applied-scope">{[periodLabel, period.timezone, period.source || copy.allSources, period.model].filter(Boolean).join(" · ")}</p>
          <div className="kpi-grid">
            <div className="kpi">
              <div className="kpi-label">{copy.kpiTotal}</div>
              <div className="kpi-value num">{formatNumber(overview.total.total_tokens)} <small>Token</small></div>
            </div>
            <div className="kpi">
              <div className="kpi-label">{copy.kpiDay}</div>
              <div className="kpi-value num">{formatNumber(overview.last_24h.total_tokens)} <small>Token</small></div>
            </div>
            <div className="kpi">
              <div className="kpi-label">{copy.kpiCost}</div>
              <div className="kpi-value num">{formatUsd(overview.total_cost_usd)}</div>
              <div className="kpi-label">{copy.bucketCostBasis}</div>
            </div>
            <div className="kpi">
              <div className="kpi-label">{copy.kpiSources}</div>
              <div className="kpi-value num">{formatNumber(overview.source_count)}</div>
            </div>
          </div>
        </div>
      </div>
      <SummaryCards status={summaryStatus} summary={summary} reason={summaryReason} copy={copy} />
    </section>
  );
}
