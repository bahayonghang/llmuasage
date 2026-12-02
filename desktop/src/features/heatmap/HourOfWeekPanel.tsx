import { HeatScale } from "./HeatScale";
import type { Copy } from "../../app/i18n";
import type { HourOfWeekCell, SecondarySectionStatus } from "../../app/types";

const WEEKDAY_KEYS = [
  "weekdayMon",
  "weekdayTue",
  "weekdayWed",
  "weekdayThu",
  "weekdayFri",
  "weekdaySat",
  "weekdaySun",
] as const;

function cellLevel(value: number, max: number): number {
  if (!value || !max) {
    return 0;
  }
  if (value <= max * 0.25) {
    return 1;
  }
  if (value <= max * 0.5) {
    return 2;
  }
  if (value <= max * 0.75) {
    return 3;
  }
  return 4;
}

export function HourOfWeekPanel({
  status,
  cells,
  reason,
  copy,
}: {
  status: SecondarySectionStatus;
  cells: HourOfWeekCell[] | null;
  reason?: string;
  copy: Copy;
}) {
  const rows = Array.isArray(cells) ? cells : [];
  const max = Math.max(0, ...rows.map((row) => Number(row.total_tokens) || 0));
  const byCell = new Map(rows.map((row) => [`${row.dow}:${row.hour}`, row]));
  const active = rows.filter((row) => row.event_count > 0 || row.total_tokens > 0);
  const time = (hour: number) => `${String(hour).padStart(2, "0")}:00`;
  const degraded = status === "degraded";
  const loading = status === "loading";

  return (
    <section id="hour-of-week" className="block" data-testid="hour-of-week-panel" data-state={status}>
      <h2 className="section-title">{copy.hourOfWeekTitle}</h2>
      {loading ? (
        <p className="muted">{copy.secondaryLoading}</p>
      ) : degraded || !active.length ? (
        <p className="muted">{reason || copy.emptyRows}</p>
      ) : (
        <>
          {!max && <p className="muted">{copy.recordedZero}</p>}
          <div className="hour-grid" role="img" aria-label={copy.hourOfWeekTitle}>
            <div className="hour-row" aria-hidden="true">
              <span />
              {Array.from({ length: 24 }, (_, hour) => <span key={hour}>{hour % 3 === 0 ? hour : ""}</span>)}
            </div>
            {WEEKDAY_KEYS.map((key, dow) => (
              <div key={key} className="hour-row">
                <div className="hour-dow">{copy[key]}</div>
                {Array.from({ length: 24 }, (_, hour) => {
                  const cell = byCell.get(`${dow}:${hour}`);
                  const tokens = Number(cell?.total_tokens) || 0;
                  return (
                    <span
                      key={hour}
                      className={`hour-cell hm-l${cellLevel(tokens, max)}`}
                      title={`${copy[key]} ${time(hour)} · ${tokens} ${copy.tokenUnit} · ${cell?.event_count || 0} ${copy.requestUnit}`}
                    />
                  );
                })}
              </div>
            ))}
          </div>
          <HeatScale copy={copy} />
          <details className="hour-values">
            <summary>{copy.exactHours}</summary>
            <table className="data-table">
              <thead><tr><th>{copy.range}</th><th className="num">{copy.cardTokens}</th><th className="num">{copy.cardRequests}</th></tr></thead>
              <tbody>{active.map((row) =>
                <tr key={`${row.dow}:${row.hour}`}><td>{copy[WEEKDAY_KEYS[row.dow]]} {time(row.hour)}</td>
                  <td className="num">{row.total_tokens}</td><td className="num">{row.event_count}</td></tr>)}</tbody>
            </table>
            <p className="muted">{copy.noOtherActivity}</p>
          </details>
        </>
      )}
    </section>
  );
}
