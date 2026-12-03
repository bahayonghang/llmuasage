import type { Copy } from "../../app/i18n";
import type { TrendPoint } from "../../app/types";

export function TrendsPanel({ trends, copy, timezone }: { trends: TrendPoint[]; copy: Copy; timezone?: string | null }) {
  const first = trends[0]?.label ?? "";
  const unit = first.length === 4 || first.includes("–") ? copy.yearBucket : first.includes("T") ? copy.hourBucket : first.length === 10 ? copy.dayBucket : copy.monthBucket;
  return (
    <section id="trends" className="block" data-testid="trends-panel">
      <div className="section-eyebrow">{copy.navTrend}</div>
      <h2 className="section-title">{copy.trendsTitle}</h2>
      {trends.length === 0 ? (
        <p className="muted">{copy.emptyRows}</p>
      ) : (
        <div className="statistics-table" role="region" aria-label={copy.trendsTitle} tabIndex={0}>
          <table className="data-table">
            <thead>
              <tr>
                <th>{[unit, timezone].filter(Boolean).join(" · ")}</th>
                <th className="num">{copy.metricTokens}</th>
              </tr>
            </thead>
            <tbody>
              {trends.map((row) => (
                <tr key={row.label}>
                  <td>{row.label}</td>
                  <td className="num">{row.total_tokens}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  );
}
