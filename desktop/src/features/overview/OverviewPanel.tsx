import type { Copy } from "../../app/i18n";
import type { FilterDto, Locale, SecondarySectionState } from "../../app/types";
import { clearMarkup, distributionMarkup, periodReadout, summaryMarkup, type StatisticsDistribution, type StatisticsSummary } from "../../../../src/web/assets/render/statistics.js";

export function OverviewPanel({ summary, distribution, period, copy, locale, onFilter, onRetry, onViewAll }: {
  summary: StatisticsSummary;
  distribution: SecondarySectionState<StatisticsDistribution>;
  period: FilterDto;
  copy: Copy;
  locale: Locale;
  onFilter: (key: "source" | "model", value: string) => void;
  onRetry: () => void;
  onViewAll: () => void;
}) {
  const { since, until } = period;
  let periodLabel = copy.rangeAll;
  if (period.range === "rolling24h" && period.as_of) {
    const end = new Date(period.as_of);
    const start = new Date(end.valueOf() - 86400000);
    const format = new Intl.DateTimeFormat(locale, { timeZone: period.timezone || undefined, dateStyle: "short", timeStyle: "medium" });
    periodLabel = [copy.rangeRolling, format.formatRange(start, end)].join(" · ");
    if (since && since === until) periodLabel += " · " + since;
  } else if (since && until) periodLabel = since === until ? since : [since, until].join(" – ");
  else if (since) periodLabel = copy.since + " " + since;
  else if (until) periodLabel = copy.until + " " + until;
  return (
    <section id="overview" className="block local-statistics" data-testid="overview-panel" onClick={event => {
      const target = event.target as HTMLElement;
      const button = target.closest<HTMLButtonElement>("[data-stat-filter]");
      const key = button?.dataset.statFilter;
      if (key === "source" || key === "model") onFilter(key, button?.dataset.value || "");
      if (target.closest("[data-stat-retry]")) onRetry();
      if (target.closest("[data-view-all]")) onViewAll();
    }} onInput={event => {
      const slider = event.target as HTMLInputElement;
      if (!slider.matches("[data-stat-period]")) return;
      const bucket = distribution.payload?.periods[Number(slider.value)];
      const readout = event.currentTarget.querySelector("[data-stat-readout]");
      if (bucket && readout) { readout.textContent = periodReadout(bucket,locale); slider.setAttribute("aria-valuetext",bucket.label); }
    }}>
      <div data-testid="hero">
        <h1>{copy.navUsage}</h1>
        <p className="applied-scope">{[periodLabel, period.timezone || Intl.DateTimeFormat().resolvedOptions().timeZone, period.source || copy.allSources, period.model, period.host_id, period.project_hash].filter(Boolean).join(" · ")}</p>
        <div dangerouslySetInnerHTML={{ __html: clearMarkup(period,locale) }}/>
        <div id="statistics-summary" data-testid="summary-cards" dangerouslySetInnerHTML={{ __html: summaryMarkup(summary,locale,period.timezone) }}/>
      </div>
      <div aria-live="polite" dangerouslySetInnerHTML={{ __html: distributionMarkup(distribution.payload,distribution.status,locale,period) }}/>
    </section>
  );
}
