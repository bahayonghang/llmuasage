import { useLayoutEffect, useRef } from "react";
import { renderSessionAnalysis, type SessionAnalysis } from "../../../../src/web/assets/render/session-analysis.js";
import type { FilterDto, Locale, SecondarySectionState } from "../../app/types";
import type { Copy } from "../../app/i18n";

export function SessionAnalysisPanel({result, filter, locale, copy, onRetry}: {
  result: SecondarySectionState<SessionAnalysis>; filter: FilterDto; locale: Locale; copy: Copy; onRetry: () => void;
}) {
  const root = useRef<HTMLDivElement>(null);
  const retry = useRef(onRetry);
  retry.current = onRetry;
  const dates = [filter.since,filter.until].filter(Boolean).join(" – ");
  const period = filter.range === "rolling24h" ? copy.rangeRolling : dates || copy.rangeAll;
  const scope = [period, filter.range === "rolling24h" ? dates : "",
    filter.source,filter.model,filter.host_id,filter.project_hash].filter(Boolean).join(" · ");
  useLayoutEffect(() => {
    if (root.current) renderSessionAnalysis(root.current, {data: result.payload, status: result.status === "degraded" ? "error" : result.status,
      locale, timezone:filter.timezone || Intl.DateTimeFormat().resolvedOptions().timeZone, scope, onRetry: () => retry.current()});
  }, [result.payload,result.status,locale,filter.timezone,scope]);
  return <div className="block" id="session-analysis" ref={root} />;
}
