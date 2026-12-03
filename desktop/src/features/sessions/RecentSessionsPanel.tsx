import { useEffect, useRef } from "react";
import { RecentSessions, renderRecentSessions } from "../../../../src/web/assets/render/recent-sessions.js";
import type { FilterDto, Locale } from "../../app/types";

export function RecentSessionsPanel({ list, filter, revision, locale, onOpen }: {
  list: RecentSessions; filter: FilterDto; revision: number; locale: Locale;
  onOpen: (id: string, label: string) => void;
}) {
  const root = useRef<HTMLDivElement>(null);
  const open = useRef(onOpen);
  open.current = onOpen;
  useEffect(() => {
    if (revision && root.current && list.key === JSON.stringify(filter)) renderRecentSessions(root.current, list, {
      locale, timezone: filter.timezone ?? undefined, onOpen: (id, label) => open.current(id, label),
    });
  }, [list, filter, revision, locale]);
  return <div ref={root} className="panel" id="recent-sessions" />;
}
