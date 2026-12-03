import type { FilterDto, FilterState, RangePreset, SyncStartDto } from "./types";

export const RANGE_TO_TREND_WINDOW: Record<Exclude<RangePreset, "custom">, string> = {
  today: "day",
  rolling24h: "day",
  "1d": "day",
  "7d": "week",
  "30d": "month",
  all: "all",
};

function resolvedTimezone(): string | undefined {
  return Intl.DateTimeFormat().resolvedOptions().timeZone || undefined;
}

function assignIfPresent(target: FilterDto, key: keyof FilterDto, value?: string): void {
  if (value) {
    target[key] = value;
  }
}

export function rangeToFilterDto(state: FilterState, now = new Date()): FilterDto {
  const dto: FilterDto = {};
  const timezone = !state.timezone || state.timezone === "local" ? resolvedTimezone()
    : state.timezone === "Z" ? "UTC" : state.timezone;
  const instant = state.asOf ? new Date(state.asOf) : now;
  assignIfPresent(dto, "timezone", timezone);
  assignIfPresent(dto, "start_at", state.start_at);
  assignIfPresent(dto, "end_at", state.end_at);
  assignIfPresent(dto, "source", state.source);
  assignIfPresent(dto, "model", state.model);
  assignIfPresent(dto, "project_hash", state.project_hash);
  assignIfPresent(dto, "host_id", state.host_id);

  const range = state.parentRange ?? state.range;
  if (state.asOf || range === "rolling24h") {
    dto.as_of = instant.toISOString();
    dto.range = range;
  }
  if (range === "today" || range === "1d" || range === "7d" || range === "30d") {
    const localDay = new Intl.DateTimeFormat("en-CA", {
      timeZone: timezone, year: "numeric", month: "2-digit", day: "2-digit",
    }).format(instant);
    const start = new Date(localDay + "T00:00:00Z");
    const days = { today: 0, "1d": 1, "7d": 6, "30d": 29 }[range];
    start.setUTCDate(start.getUTCDate() - days);
    dto.since = start.toISOString().slice(0, 10);
    dto.until = localDay;
  }
  if (state.range === "custom") {
    assignIfPresent(dto, "since", state.since);
    assignIfPresent(dto, "until", state.until);
  }

  return dto;
}

export function windowFromState(state: FilterState): string {
  if (state.range === "custom") {
    if (state.since && state.until) {
      const days = (Date.parse(state.until) - Date.parse(state.since)) / 86400000 + 1;
      return days <= 2 ? "day" : days <= 62 ? "week" : "all";
    }
    return state.asOf ? "all" : state.window || "day";
  }
  return RANGE_TO_TREND_WINDOW[state.range];
}

export function syncOptionsFromState(state: FilterState): SyncStartDto {
  const dto: SyncStartDto = {};
  if (state.source) {
    dto.source = state.source;
  }
  if (["1d", "rolling24h", "today"].includes(state.range)) {
    dto.recent_days = 1;
  } else if (state.range === "7d") {
    dto.recent_days = 7;
  } else if (state.range === "30d") {
    dto.recent_days = 30;
  }
  return dto;
}

export function applyRange(state: FilterState, range: RangePreset): FilterState {
  const selection = { ...state, start_at: undefined, end_at: undefined };
  if (range === "custom") {
    return { ...selection, range, asOf: new Date().toISOString(), parentRange: undefined, window: state.window || "day" };
  }
  return {
    ...selection,
    range,
    asOf: new Date().toISOString(),
    parentRange: undefined,
    window: RANGE_TO_TREND_WINDOW[range],
    since: undefined,
    until: undefined,
  };
}
