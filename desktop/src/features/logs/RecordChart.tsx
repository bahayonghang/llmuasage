import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { renderRecordChart, type RecordDistribution, type RecordDrill, type RecordMetric, type RecordSplit } from "../../../../src/web/assets/render/records.js";
import { allocateRequestId, invokeCommand, normalizeInvokeError } from "../../runtime/invoke";
import type { FilterDto, Locale } from "../../app/types";
import type { createSectionQueue } from "../../app/secondary";

export function RecordChart({ filter, schedule, locale, trail, onDrill, onUndo }: {
  filter: FilterDto; schedule: ReturnType<typeof createSectionQueue>; locale: Locale; trail: RecordDrill[];
  onDrill: (drill: RecordDrill) => void; onUndo: () => void;
}) {
  const panel = useRef<HTMLDivElement>(null);
  const [metric, setMetric] = useState<RecordMetric>("tokens");
  const [split, setSplit] = useState<RecordSplit>("model");
  const [attempt, retry] = useState(0);
  const [result, setResult] = useState<{status: "loading" | "ready" | "error"; data?: RecordDistribution; error?: string}>({status: "loading"});
  useEffect(() => {
    let active = true;
    let started = false;
    const requestId = allocateRequestId();
    setResult({status: "loading"});
    void schedule(`record-distribution:${requestId}`, async () => {
      if (!active) return;
      started = true;
      try { return await invokeCommand<RecordDistribution>("statistics_distribution", {request: { request_id: requestId, filter, metric, split }}); } finally { started = false; }
    }).then(data => { if (active) setResult({status: "ready", data}); })
      .catch(cause => { if (active) setResult({status: "error", error: normalizeInvokeError(cause).message}); });
    return () => {
      active = false;
      if (started) void invokeCommand("cancel_queries", {request: {request_ids: [requestId]}});
    };
  }, [filter, schedule, metric, split, attempt]);
  useLayoutEffect(() => {
    if (!panel.current) return;
    renderRecordChart(panel.current, { ...result, locale, timezone: filter.timezone, trail, metric, split, onDrill, onUndo,
      onChange: (key, value) => key === "metric" ? setMetric(value as RecordMetric) : setSplit(value as RecordSplit),
      onRetry: () => retry(value => value + 1),
    });
  }, [result, locale, filter.timezone, trail, metric, split, onDrill, onUndo]);
  return <div id="record-chart" className="block" ref={panel} />;
}
