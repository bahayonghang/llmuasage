import { useLayoutEffect, useRef, useState } from "react";
import { HeatScale } from "./HeatScale";
import type { Copy } from "../../app/i18n";
import type { HeatmapPoint, SecondarySectionStatus } from "../../app/types";
import { heatmapLevels } from "./heatmap";

export function HeatmapPanel({
  status,
  rows,
  reason,
  selectedDate,
  since,
  until,
  copy,
  onDateClick,
}: {
  status: SecondarySectionStatus;
  rows: HeatmapPoint[] | null;
  reason?: string;
  selectedDate?: string | null;
  since?: string;
  until?: string;
  copy: Copy;
  onDateClick: (date: string) => void;
}) {
  const [inspectedDate, inspect] = useState<string>();
  const panel = useRef<HTMLElement>(null);
  const keyboardDate = useRef<string | null>(null);
  useLayoutEffect(() => {
    const date = keyboardDate.current;
    if (!date || status === "loading") return;
    keyboardDate.current = null;
    if (document.activeElement !== document.body) return;
    const buttons = panel.current?.querySelectorAll<HTMLButtonElement>("[data-date]");
    Array.from(buttons ?? []).find((button) => button.dataset.date === date)?.focus({ preventScroll: true });
  }, [status, rows]);

  const points = (Array.isArray(rows) ? rows : []).filter((row) => (!since || row.date >= since) && (!until || row.date <= until));
  const degraded = status === "degraded";
  const loading = status === "loading";
  const hasEvents = points.some((row) => Number(row.event_count) > 0);
  const levels = heatmapLevels(points.map((row) => Number(row.total_tokens) || 0));

  const inspected = points.find((row) => row.date === inspectedDate)
    || points.find((row) => row.date === selectedDate) || points.find((row) => row.event_count > 0);
  const describe = (row: HeatmapPoint) =>
    `${row.date} · ${row.total_tokens} ${copy.tokenUnit} · ${row.event_count} ${copy.logsRecordUnit}`;

  return (
    <section ref={panel} id="heatmap" className="block" data-testid="heatmap-panel" data-state={status}>
      <h2 className="section-title">{copy.heatmapTitle}</h2>
      {points.length > 0 && <p className="muted">{points[0].date} – {points.at(-1)?.date}</p>}
      {loading ? (
        <p className="muted">{copy.secondaryLoading}</p>
      ) : degraded || (!hasEvents && !selectedDate) ? (
        <p className="muted" data-testid="heatmap-empty">
          {reason || copy.emptyRows}
        </p>
      ) : (
        <>
          <div className={`heatmap-grid${points.length <= 31 ? " short-range" : ""}`}>
            {points.map((row, index) => (
              <button
                key={row.date}
                type="button"
                className={`heatmap-cell hm-l${levels[index] ?? 0}${selectedDate === row.date ? " selected" : ""}`}
                data-date={row.date}
                data-testid={`heatmap-date-${row.date}`}
                aria-label={describe(row)}
                title={describe(row)}
                tabIndex={points.length <= 31 || inspected?.date === row.date ? 0 : -1}
                onKeyDown={(event) => {
                  const moves: Record<string, number> = { ArrowRight: 1, ArrowLeft: -1, ArrowDown: 7, ArrowUp: -7 };
                  if (!(event.key in moves)) return;
                  event.preventDefault();
                  const next = Math.max(0, Math.min(points.length - 1, index + moves[event.key]));
                  event.currentTarget.parentElement?.querySelectorAll("button")[next]?.focus();
                }}
                onFocus={() => inspect(row.date)}
                onMouseEnter={() => inspect(row.date)}
                aria-pressed={selectedDate === row.date}
                onClick={(event) => {
                  keyboardDate.current = event.detail === 0 && document.activeElement === event.currentTarget ? row.date : null;
                  if (row.event_count > 0) onDateClick(row.date);
                }}
              >{points.length <= 31 ? row.date.slice(5) : null}</button>
            ))}
          </div>
          <div className="heatmap-readout">
            <span>{inspected && describe(inspected)}</span>
            <HeatScale copy={copy} />
          </div>
        </>
      )}
    </section>
  );
}
