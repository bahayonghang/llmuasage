import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { renderRecordChart, type RecordDistribution, type RecordDrill, type RecordMetric, type RecordSplit } from "../../../../src/web/assets/render/records.js";
import { allocateRequestId, invokeCommand, normalizeInvokeError } from "../../runtime/invoke";
import type { FilterDto, Locale } from "../../app/types";
import type { createSectionQueue } from "../../app/secondary";

export type RecordChartView = { metric: RecordMetric; split: RecordSplit };

export function RecordChart({ filter, schedule, read = invokeCommand, locale, trail, view, onViewChange, onDrill, onUndo, onReady }: {
  read?: typeof invokeCommand;
  filter: FilterDto; schedule: ReturnType<typeof createSectionQueue>; locale: Locale; trail: RecordDrill[];
  view: RecordChartView; onViewChange: (view: RecordChartView) => void;
  onDrill: (drill: RecordDrill) => void; onUndo: () => void; onReady?: () => void;
}) {
  const panel = useRef<HTMLDivElement>(null);
  const { metric, split } = view;
  const [attempt, retry] = useState(0);
  const selection = useMemo(() => ({filter, metric, split, attempt}), [filter, metric, split, attempt]);
  const [result, setResult] = useState<{
    selection: typeof selection; status: "ready" | "error"; data?: RecordDistribution; error?: string;
  }>();
  const callbacks = useRef({onDrill, onUndo, onReady});
  callbacks.current = {onDrill, onUndo, onReady};
  useEffect(() => {
    let active = true;
    let started = false;
    const requestId = allocateRequestId();
    void schedule(`record-distribution:${requestId}`, async () => {
      if (!active) return;
      started = true;
      try {
        return await read<RecordDistribution>("statistics_distribution", {
          request: {request_id: requestId, filter: selection.filter, metric: selection.metric, split: selection.split},
        });
      } finally {
        started = false;
      }
    }).then(data => { if (active) setResult({selection, status: "ready", data}); })
      .catch(cause => { if (active) setResult({selection, status: "error", error: normalizeInvokeError(cause).message}); });
    return () => {
      active = false;
      if (started) void invokeCommand("cancel_queries", {request: {request_ids: [requestId]}});
    };
  }, [selection, schedule, read]);
  useLayoutEffect(() => {
    if (!panel.current) return;
    const visible = result?.selection === selection ? result : {status: "loading" as const};
    renderRecordChart(panel.current, { ...visible, locale, timezone: filter.timezone, trail, metric, split,
      onDrill: drill => callbacks.current.onDrill(drill), onUndo: () => callbacks.current.onUndo(),
      onChange: (key, value) => onViewChange({ ...view, [key]: value }),
      onRetry: () => retry(value => value + 1),
    });
    if (visible.status === "ready") callbacks.current.onReady?.();
  }, [selection, result, locale, filter.timezone, trail, view, metric, split, onViewChange]);
  return <div id="record-chart" className="block" ref={panel} />;
}
