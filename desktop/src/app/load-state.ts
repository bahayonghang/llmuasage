import { allocateRequestId, invokeCommand } from "../runtime/invoke";
import { rangeToFilterDto, windowFromState } from "./filters";
import type { StatisticsSummary } from "../../../src/web/assets/render/statistics.js";
import type { FilterDto, FilterState, UsageSnapshot } from "./types";

export const CORE_SLOW_MS = 2000;
export const CORE_FAIL_MS = 6000;

export type LoadControllerDeps = {
  invokeCommand?: typeof invokeCommand;
  allocateRequestId?: typeof allocateRequestId;
  now?: () => Date;
  coreCommand?: () => "statistics_summary" | "dashboard_usage" | "dashboard_interactive" | null;
  onSectionsOnly?: (generation: number, filter: FilterDto) => void;
  slowMs?: number;
  failMs?: number;
  onStart?: (generation: number, state: FilterState, filter: FilterDto) => void;
  onSlow?: (generation: number) => void;
  onFail?: (generation: number, error: unknown) => void;
  onSummary?: (generation: number, summary: StatisticsSummary, filter: FilterDto) => void;
  onSnapshot?: (generation: number, snapshot: UsageSnapshot, filter: FilterDto) => void;
};

export type LoadController = {
  generation: number;
  inflightIds: number[];
  loadDashboardProgressive: (state: FilterState) => Promise<UsageSnapshot | null>;
};

export function createLoadController(deps: LoadControllerDeps = {}): LoadController {
  const invoke = deps.invokeCommand ?? invokeCommand;
  const nextId = deps.allocateRequestId ?? allocateRequestId;
  const slowMs = deps.slowMs ?? CORE_SLOW_MS;
  const failMs = deps.failMs ?? CORE_FAIL_MS;

  const controller: LoadController = {
    generation: 0,
    inflightIds: [],
    async loadDashboardProgressive(state: FilterState) {
      controller.generation += 1;
      const generation = controller.generation;
      const previousIds = [...controller.inflightIds];
      controller.inflightIds = [];
      const command = deps.coreCommand ? deps.coreCommand() : "dashboard_interactive";

      const filter = rangeToFilterDto(state, deps.now?.() ?? new Date());
      const window = windowFromState(state);
      deps.onStart?.(generation, state, filter);

      let slowTimer: ReturnType<typeof setTimeout> | undefined;
      let failTimer: ReturnType<typeof setTimeout> | undefined;
      let timedOut = false;

      const clearTimers = () => {
        if (slowTimer !== undefined) clearTimeout(slowTimer);
        if (failTimer !== undefined) clearTimeout(failTimer);
      };

      try {
        if (previousIds.length > 0) {
          await invoke("cancel_queries", { request: { request_ids: previousIds } });
        }
        if (generation !== controller.generation) return null;
        if (!command) {
          deps.onSectionsOnly?.(generation, filter);
          return null;
        }
        const requestId = nextId();
        controller.inflightIds.push(requestId);

        slowTimer = setTimeout(() => {
          if (generation === controller.generation) {
            deps.onSlow?.(generation);
          }
        }, slowMs);

        const snapshot = await Promise.race([
          invoke<UsageSnapshot | StatisticsSummary>(command, {
            request: { request_id: requestId, filter, window },
          }),
          new Promise<never>((_, reject) => {
            failTimer = setTimeout(() => {
              timedOut = true;
              void invoke("cancel_queries", { request: { request_ids: [requestId] } });
              reject(Object.assign(new Error("dashboard query exceeded timeout"), { code: "timeout" }));
            }, failMs);
          }),
        ]);

        if (generation !== controller.generation || timedOut) {
          return null;
        }
        clearTimers();
        if ("session_count" in snapshot) {
          deps.onSummary?.(generation, snapshot, filter);
          return null;
        }
        deps.onSnapshot?.(generation, snapshot, filter);
        return snapshot;
      } catch (error) {
        if (generation === controller.generation) {
          deps.onFail?.(generation, error);
        }
        return null;
      } finally {
        clearTimers();
      }
    },
  };

  return controller;
}
