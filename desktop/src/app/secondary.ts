import { allocateRequestId, invokeCommand } from "../runtime/invoke";

import type {
  ExplorerQueryState,
  FilterDto,
  FilterState,
  LogsNavigationIntent,
} from "./types";

export const SECONDARY_SECTIONS = Object.freeze([
  "activity",
  "tools",
  "optimize",
  "explorer",
  "compare",
  "home_overview",
  "heatmap",
  "trends_daily",
  "top_sessions",
  "hour_of_week",
  "source_options",
  "statistics_distribution",
  "statistics_summary",
  "session_analysis",
  "recent_sessions",
] as const);

export type SecondarySection = (typeof SECONDARY_SECTIONS)[number];

export const PAGE_SECTIONS = {
  overview: ["statistics_distribution"],
  records: ["heatmap", "source_options"],
  sessions: ["session_analysis", "top_sessions", "hour_of_week", "source_options", "recent_sessions"],
  behavior: ["activity", "tools", "optimize", "compare", "source_options"],
  explorer: ["explorer", "source_options"],
  status: [],
  quota: [],
} as const satisfies Record<string, readonly SecondarySection[]>;

export type DashboardPage = keyof typeof PAGE_SECTIONS;

export function pageForAnchor(anchor: string): DashboardPage {
  if (Object.hasOwn(PAGE_SECTIONS, anchor)) return anchor as DashboardPage;
  if (["logs", "heatmap", "calendar-heatmap"].includes(anchor)) return "records";
  if (["top-sessions", "hour-of-week"].includes(anchor)) return "sessions";
  if (anchor.startsWith("explorer-")) return "explorer";
  if (["sync-center", "sync-command-center", "trends", "models", "sources", "hosts", "projects", "costs"].includes(anchor)) return "status";
  return "overview";
}

export const SECONDARY_CONCURRENCY = 2;

export const LOGS_NAVIGATE_EVENT = "llmusage:logs-navigate";

export const DEFAULT_EXPLORER_QUERY: ExplorerQueryState = {
  granularity: "day",
  metric: "attributed_cost_usd",
  group_by: "source",
  session_id: "",
  tool_name: "",
  tool_kind: "",
  token_type: "",
  include_other: true,
  include_non_tool: true,
  limit: 8,
};

export type SecondaryLoader = () => Promise<unknown>;

/** One pair of slots across page loads, sorting and explicit export. */
export function createSectionQueue() {
  const waiting: (() => void)[] = [];
  const pending = new Map<string, Promise<unknown>>();
  let running = 0;

  return function request<T>(key: string, load: () => Promise<T>): Promise<T> {
    const existing = pending.get(key);
    if (existing) return existing as Promise<T>;
    const promise = new Promise<T>((resolve, reject) => {
      const start = () => {
        running += 1;
        void load().then(resolve, reject).finally(() => {
          pending.delete(key);
          running -= 1;
          waiting.shift()?.();
        });
      };
      if (running < SECONDARY_CONCURRENCY) start();
      else waiting.push(start);
    });
    pending.set(key, promise);
    return promise;
  };
}

export type HeatmapDrill = {
  date: string | null;
  previous: FilterState | null;
};

export function applyHeatmapDateClick(
  current: FilterState,
  drill: HeatmapDrill,
  date: string,
): { filter: FilterState; drill: HeatmapDrill } {
  const original = drill.previous ?? current;
  if ((original.since && date < original.since) || (original.until && date > original.until)) {
    return { filter: current, drill };
  }
  if (drill.date === date) {
    return {
      filter: {
        ...current,
        parentRange: drill.previous?.parentRange,
        range: drill.previous?.range ?? "all",
        window: drill.previous?.window ?? "all",
        since: drill.previous?.since,
        until: drill.previous?.until,
      },
      drill: { date: null, previous: null },
    };
  }
  return {
    filter: {
      ...current,
      range: "custom",
      parentRange: current.parentRange ?? current.range,
      since: date,
      until: date,
      window: current.window || "day",
    },
    drill: { date, previous: drill.previous ?? { ...current } },
  };
}

export function emitLogsNavigationIntent(session: string): LogsNavigationIntent {
  const intent: LogsNavigationIntent = { session };
  window.dispatchEvent(new CustomEvent(LOGS_NAVIGATE_EVENT, { detail: intent }));
  return intent;
}

export function shouldPaintSupportData(level: string | undefined): boolean {
  return level === "normalized" || level === "low_sample";
}

function nonempty(value?: string): string | undefined {
  const trimmed = value?.trim();
  return trimmed ? trimmed : undefined;
}

export function toExplorerDto(
  filter: FilterDto,
  requestId: number,
  query: ExplorerQueryState,
) {
  return {
    request_id: requestId,
    filter,
    granularity: query.granularity,
    metric: query.metric,
    group_by: query.group_by,
    session_id: nonempty(query.session_id),
    tool_name: nonempty(query.tool_name),
    tool_kind: nonempty(query.tool_kind),
    token_type: nonempty(query.token_type),
    include_other: query.include_other,
    include_non_tool: query.include_non_tool,
    limit: query.limit,
  };
}

export type SecondaryLoaderDeps = {
  filter: FilterDto;
  explorer: ExplorerQueryState;
  sessionsSort: string;
  includePricing?: boolean;
  recentCursor?: string | null;
  invokeCommand?: typeof invokeCommand;
  allocateRequestId?: typeof allocateRequestId;
  onRequestId?: (id: number) => void;
  isCurrent?: () => boolean;
};

export function createSecondaryLoaders(
  deps: SecondaryLoaderDeps,
): Record<SecondarySection, SecondaryLoader> {
  const invoke = deps.invokeCommand ?? invokeCommand;
  const nextId = deps.allocateRequestId ?? allocateRequestId;

  const begin = (): number | null => {
    if (deps.isCurrent && !deps.isCurrent()) {
      return null;
    }
    const requestId = nextId();
    deps.onRequestId?.(requestId);
    return requestId;
  };

  const secondaryRequest = (command: SecondarySection | "home_overview_compact"): SecondaryLoader => async () => {
    const requestId = begin();
    if (requestId === null) {
      return;
    }
    return invoke(command, {
      request: { request_id: requestId, filter: deps.filter },
    });
  };

  return {
    activity: secondaryRequest("activity"),
    tools: secondaryRequest("tools"),
    optimize: secondaryRequest("optimize"),
    explorer: async () => {
      const requestId = begin();
      if (requestId === null) {
        return;
      }
      return invoke("explorer", {
        request: toExplorerDto(deps.filter, requestId, deps.explorer),
      });
    },
    compare: secondaryRequest("compare"),
    home_overview: secondaryRequest("home_overview_compact"),
    heatmap: secondaryRequest("heatmap"),
    trends_daily: secondaryRequest("trends_daily"),
    top_sessions: async () => {
      const requestId = begin();
      if (requestId === null) {
        return;
      }
      return invoke("top_sessions", {
        request: {
          request_id: requestId,
          filter: deps.filter,
          sort: deps.sessionsSort,
          include_pricing: deps.includePricing,
          limit: 10,
        },
      });
    },
    hour_of_week: secondaryRequest("hour_of_week"),
    session_analysis: secondaryRequest("session_analysis"),
    recent_sessions: async () => {
      const requestId = begin();
      if (requestId === null) return;
      return invoke("recent_sessions", {request:{request_id:requestId,filter:deps.filter,page_size:20,cursor:deps.recentCursor ?? null}});
    },
    statistics_summary: secondaryRequest("statistics_summary"),
    statistics_distribution: secondaryRequest("statistics_distribution"),
    source_options: secondaryRequest("source_options"),
  };
}
