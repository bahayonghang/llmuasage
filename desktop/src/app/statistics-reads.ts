import type { RecentPage } from "../../../src/web/assets/render/recent-sessions.js";
import { invokeCommand } from "../runtime/invoke";

// Cache only completed local statistics projections. Each navigation validates the database again.
const REUSABLE = new Set(["statistics_summary", "statistics_distribution", "logs", "heatmap",
  "source_options", "session_analysis", "top_sessions", "hour_of_week"]);
const MAX_ENTRIES = 32;
const TTL_MS = 10_000;

export class StatisticsReads {
  private entries = new Map<string, { at: number; value: unknown } | undefined>();
  private recent?: { scope: string; cursor: string | null; at: number; page: RecentPage };
  private revision?: string;
  private validation?: Promise<string | undefined>;

  begin(check: Promise<string | undefined>) {
    const validation = check.then(revision => {
      if (this.validation === validation && revision !== this.revision) {
        // Drop stale values but remember bounded keys. Revisiting one after
        // another external write should issue a single validated read.
        for (const key of this.entries.keys()) this.entries.set(key, undefined);
        this.recent = undefined;
        this.revision = revision;
      }
      return revision;
    });
    this.validation = validation;
  }

  invalidate() {
    this.validation = undefined;
    this.recent = undefined;
    this.entries.clear();
  }

  async recentPage(scope: string, cursor: string | null, entering: boolean, load: () => Promise<RecentPage>) {
    const validation = this.validation;
    const revision = await validation;
    if (this.validation !== validation) throw new Error("cancelled: superseded statistics read");
    const previous = this.recent;
    if (entering && revision && previous && previous.scope === scope && previous.cursor === cursor &&
        performance.now() - previous.at < TTL_MS) return previous.page;
    const page = await load();
    if (revision && this.validation === validation) {
      this.recent = { scope, cursor:page.first_cursor ?? cursor, at:performance.now(), page };
    }
    return page;
  }

  read: typeof invokeCommand = async <T>(command: string, args?: Record<string, unknown>) => {
    const request = args?.request as Record<string, unknown> | undefined;
    const validation = this.validation;
    if (!validation || !request || !REUSABLE.has(command) ||
        (command === "logs" && (request.cursor || request.include_raw_json || request.event_key))) {
      return invokeCommand<T>(command, args);
    }
    const {request_id: _id, ...parameters} = request;
    // With no explicit end date the calendar ends on today in the report timezone.
    const filter = parameters.filter as {timezone?: string; until?: string; as_of?: string};
    const day = command === "heatmap" && !filter.until && !filter.as_of
      ? new Intl.DateTimeFormat("en-CA", {timeZone:filter.timezone}).format(new Date()) : undefined;
    const key = JSON.stringify([command, parameters, day]);
    const knownRevision = this.revision;
    // Only the active page can reach this read. A missing entry needs an IPC even
    // when the token is unchanged, so start it while runtime_info is in flight.
    const speculative = knownRevision !== undefined && !this.entries.has(key)
      ? invokeCommand<T>(command, args).then(value => ({value}), error => ({error}))
      : undefined;
    const [revision, early] = await Promise.all([validation, speculative]);
    const checkNavigation = () => {
      if (this.validation !== validation) throw new Error("cancelled: superseded statistics read");
    };
    checkNavigation();
    const previous = this.entries.get(key);
    if (revision && previous && performance.now() - previous.at < TTL_MS) return previous.value as T;
    let value: T;
    if (early && revision === knownRevision) {
      if ("error" in early) throw early.error;
      value = early.value;
    } else {
      value = await invokeCommand<T>(command, args);
      checkNavigation();
    }
    if (revision) {
      this.entries.delete(key);
      if (this.entries.size >= MAX_ENTRIES) this.entries.delete(this.entries.keys().next().value!);
      this.entries.set(key, {at:performance.now(), value});
    }
    return value;
  };
}
