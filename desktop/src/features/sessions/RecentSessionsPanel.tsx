import { useEffect, useRef } from "react";
import { RecentSessions, renderRecentSessions, type RecentPage } from "../../../../src/web/assets/render/recent-sessions.js";
import { allocateRequestId, invokeCommand } from "../../runtime/invoke";
import type { FilterDto, Locale } from "../../app/types";
import type { createSectionQueue } from "../../app/secondary";

export function RecentSessionsPanel({ list, filter, generation, locale, schedule, onOpen }: {
  list: RecentSessions; filter: FilterDto; generation: number; locale: Locale;
  schedule: ReturnType<typeof createSectionQueue>;
  onOpen: (id: string, label: string, applied: FilterDto) => void;
}) {
  const root = useRef<HTMLDivElement>(null);
  const view = useRef({ locale, onOpen });
  view.current = { locale, onOpen };
  const paint = () => {
    if (root.current) renderRecentSessions(root.current, list, {
      locale: view.current.locale, timezone: filter.timezone ?? undefined,
      onOpen: (id, label) => view.current.onOpen(id, label, filter),
    });
  };
  useEffect(() => {
    let active = true;
    const inflight = new Set<number>();
    void list.activate(JSON.stringify(filter), cursor => {
      const id = allocateRequestId();
      return schedule(`recent-sessions:${id}`, async () => {
        if (!active) throw new Error("cancelled");
        inflight.add(id);
        try {
          return await invokeCommand<RecentPage>("recent_sessions", {
            request: {request_id:id, filter, cursor, page_size:20},
          });
        } finally { inflight.delete(id); }
      });
    }, paint);
    return () => {
      active = false;
      list.version++;
      if (inflight.size) void invokeCommand("cancel_queries", {request:{request_ids:[...inflight]}});
    };
  }, [generation, filter, list, schedule]);
  useEffect(paint, [locale]);
  return <div ref={root} className="panel" id="recent-sessions" />;
}
