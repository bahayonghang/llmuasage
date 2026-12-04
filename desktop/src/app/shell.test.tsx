import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { invoke } from "@tauri-apps/api/core";
import { save } from "@tauri-apps/plugin-dialog";
import { writeTextFile } from "@tauri-apps/plugin-fs";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  defaultSecondaryPayload,
  emptyExplorer,
  emptyInteractiveSnapshot,
  handleDesktopOpsCommand,
  hostRow,
  logRecord,
  projectRow,
  runtimeInfo,
} from "../test/fixtures";
import { COPY } from "./i18n";
import { LOGS_NAVIGATE_EVENT } from "./secondary";
import { Shell } from "./shell";
import type { InteractiveSnapshot, RuntimeInfoDto } from "./types";

const invokeMock = vi.mocked(invoke);

const statisticsSummary = {
  total_tokens:12, input_tokens:8, output_tokens:4, reasoning_output_tokens:0, cache_creation_tokens:0, cache_read_tokens:0,
  cache_read_share:0, unclassified_tokens:0, excess_tokens:0, priced_records:1, source_reported_records:0,
  cost_usd:0, event_count:1, session_count:1, active_days:1,
};
const distribution = {periods:[],models:[],sources:[]};
const SECONDARY_COMMANDS = new Set([
  "statistics_distribution",
  "activity",
  "tools",
  "optimize",
  "explorer",
  "compare",
  "home_overview_compact",
  "heatmap",
  "trends_daily",
  "top_sessions",
  "hour_of_week",
]);

function installInvoke(
  snapshot: InteractiveSnapshot = emptyInteractiveSnapshot(),
  info: RuntimeInfoDto = runtimeInfo(),
  secondary: Record<string, unknown> = {},
) {
  invokeMock.mockImplementation(async (command: string, args?: unknown) => {
    const ops = handleDesktopOpsCommand(command, args);
    if (ops !== undefined) {
      return ops;
    }
    if (command === "recent_sessions") return {rows:[],next_cursor:null};
    if (command === "session_analysis") return {summary:statisticsSummary, days:[], models:[], projects:[]};
    if (command === "statistics_summary") return statisticsSummary;
    if (command === "statistics_distribution") return secondary.statistics_distribution ?? distribution;
    if (command === "source_options") return snapshot.sources.map(row => row.source);
    if (command === "runtime_info") {
      return info;
    }
    if (command === "dashboard_usage" || command === "dashboard_interactive") {
      return snapshot;
    }
    if (command === "cancel_queries") {
      return null;
    }
    if (command === "start_sync") {
      return {
        job_id: "job-1",
        status: "running",
        summary: null,
        error: null,
        started_at: "2026-09-04T00:00:00Z",
        finished_at: null,
      };
    }
    if (command === "cancel_job") {
      return true;
    }
    if (command === "job_snapshot") {
      return null;
    }
    if (SECONDARY_COMMANDS.has(command)) {
      return command in secondary ? secondary[command] : defaultSecondaryPayload(command === "home_overview_compact" ? "home_overview" : command);
    }
    throw new Error(`unexpected command ${command}`);
  });
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function interactiveCalls() {
  return invokeMock.mock.calls.filter((call) => ["statistics_summary", "dashboard_usage", "dashboard_interactive"].includes(call[0]));
}

function lastCall(command: string) {
  return invokeMock.mock.calls.filter((call) => call[0] === command).at(-1);
}

describe("Shell", () => {
  afterEach(() => window.history.replaceState(null, "", window.location.pathname));

  it("reuses hot statistics reads only for the same database version and re-reads on refresh", async () => {
    const user = userEvent.setup();
    const info = Object.assign(runtimeInfo(), { statistics_revision: "fixture:1:1" });
    installInvoke(undefined, info);
    render(<Shell />);
    await screen.findByTestId("summary-cards");
    const visit = async (id: string, panel: string) => {
      await user.click(screen.getByTestId("nav-" + id));
      await screen.findByTestId(panel);
      await act(async () => {});
    };
    await visit("records", "logs-panel");
    await visit("sessions", "top-sessions-panel");
    const reads = () => invokeMock.mock.calls.filter(([cmd]) =>
      ["statistics_summary","statistics_distribution","logs","top_sessions","hour_of_week","heatmap","session_analysis","recent_sessions"].includes(cmd)).length;
    const initial = reads();
    await visit("overview", "summary-cards");
    await visit("records", "logs-panel");
    await visit("sessions", "top-sessions-panel");
    expect(reads()).toBe(initial);
    info.statistics_revision = "fixture:1:2";
    await visit("records", "logs-panel");
    expect(reads()).toBeGreaterThan(initial);
    const updated = reads();
    await user.click(screen.getByTestId("refresh-stats"));
    await waitFor(() => expect(reads()).toBeGreaterThan(updated));
  });

  it("gives the first Logs page a slot before loading source choices", async () => {
    const page = deferred<unknown>();
    const heatmap = deferred<unknown>();
    installInvoke(undefined, undefined, { heatmap: heatmap.promise });
    const original = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation(async (command, args) => command === "logs" ? page.promise : original(command, args));
    window.history.replaceState(null, "", "#records");
    render(<Shell />);
    await waitFor(() => expect(lastCall("logs")).toBeDefined());
    expect(lastCall("heatmap")).toBeDefined();
    expect(lastCall("source_options")).toBeUndefined();
    await act(async () => page.resolve({ records: [], next_cursor: null }));
    await waitFor(() => expect(lastCall("source_options")).toBeDefined());
    await act(async () => heatmap.resolve([]));
  });

  it.each(["range-7d", "nav-sessions"])("cancels pending Logs page and raw reads when following %s", async (destination) => {
    const user = userEvent.setup();
    installInvoke();
    const original = invokeMock.getMockImplementation()!;
    const pending = deferred<unknown>();
    const pendingIds: number[] = [];
    invokeMock.mockImplementation(async (command, args) => {
      if (command === "logs") {
        const req = (args as { request: { request_id: number; cursor?: string; event_key?: string } }).request;
        if (!req.cursor && !req.event_key) return { records: [logRecord("first")], next_cursor: "older" };
        pendingIds.push(req.request_id);
        return pending.promise;
      }
      return original(command, args);
    });
    window.history.replaceState(null, "", "#records");
    render(<Shell />);
    await user.click(await screen.findByTestId("logs-row-first"));
    await user.click(screen.getByTestId("logs-next"));
    expect(pendingIds).toHaveLength(2);
    await user.click(screen.getByTestId(destination));
    await waitFor(() => {
      const cancelled = invokeMock.mock.calls.filter(([name]) => name === "cancel_queries")
        .flatMap(([, args]) => (args as { request: { request_ids: number[] } }).request.request_ids);
      expect(cancelled).toEqual(expect.arrayContaining(pendingIds));
    });
    await act(async () => pending.resolve({ records: [logRecord("stale")], next_cursor: null }));
    expect(screen.queryByTestId("logs-row-stale")).toBeNull();
  });

  it("refreshes Records on manual, automatic and completed sync while retaining a historical page", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const user = userEvent.setup();
    installInvoke();
    const original = invokeMock.getMockImplementation()!;
    let firstPages = 0;
    invokeMock.mockImplementation(async (command, args) => {
      if (command === "job_snapshot") return { job_id: "job-1", status: "completed" };
      if (command === "logs") {
        const { cursor } = (args as { request: { cursor?: string } }).request;
        if (cursor) return { records: [logRecord("history")], next_cursor: null };
        firstPages++;
        return { records: [logRecord(`fresh-${firstPages}`)], next_cursor: "older" };
      }
      return original(command, args);
    });
    window.history.replaceState(null, "", "#records");
    render(<Shell />);
    await screen.findByTestId("logs-row-fresh-1");
    await user.click(screen.getByTestId("refresh-stats"));
    await screen.findByTestId("logs-row-fresh-2");
    await user.click(screen.getByTestId("auto-refresh-30000"));
    await act(async () => { await vi.advanceTimersByTimeAsync(30_000); });
    await screen.findByTestId("logs-row-fresh-3");
    await user.click(screen.getByTestId("sync-button"));
    await screen.findByTestId("cancel-sync-button");
    await act(async () => { await vi.advanceTimersByTimeAsync(800); });
    await screen.findByTestId("logs-row-fresh-4");
    await user.click(screen.getByTestId("logs-next"));
    await screen.findByTestId("logs-row-history");
    await user.click(screen.getByTestId("refresh-stats"));
    await act(async () => { await vi.advanceTimersByTimeAsync(30_000); });
    expect(screen.getByTestId("logs-row-history")).toBeVisible();
    expect(firstPages).toBe(4);
  });

  it("loads direct Sessions and sorts through the same two slots before any other breakdown", async () => {
    const user = userEvent.setup();
    installInvoke();
    const original = invokeMock.getMockImplementation()!;
    const initialRank = deferred<unknown>();
    const hours = deferred<unknown>();
    const costRank = deferred<unknown>();
    invokeMock.mockImplementation(async (command, args) => {
      if (command === "dashboard_usage") throw new Error("unrelated core unavailable");
      if (command === "hour_of_week") return hours.promise;
      if (command === "top_sessions") {
        const { sort } = (args as { request: { sort: string } }).request;
        return sort === "cost" ? costRank.promise : initialRank.promise;
      }
      return original(command, args);
    });
    window.history.replaceState(null, "", "#sessions");
    render(<Shell />);
    await screen.findByTestId("session-sort-cost");
    expect(lastCall("dashboard_usage")).toBeUndefined();
    expect(lastCall("hour_of_week")).toBeDefined();
    await user.click(screen.getByTestId("session-sort-cost"));
    expect(invokeMock.mock.calls.filter(([name]) => name === "top_sessions")).toHaveLength(1);
    await act(async () => hours.resolve([]));
    await waitFor(() => expect(lastCall("top_sessions")?.[1]).toMatchObject({ request: { sort: "cost" } }));
    await act(async () => costRank.resolve(defaultSecondaryPayload("top_sessions")));
    await screen.findByTestId("session-row-sess-1");
    await act(async () => initialRank.resolve([]));
    expect(screen.getByTestId("session-row-sess-1")).toBeVisible();
  });

  it("exports the canonical session count already visible on Overview", async () => {
    installInvoke(undefined,undefined,{ home_overview_compact:{summary:{total_sessions:66}} });
    vi.mocked(save).mockResolvedValue("overview.csv");
    render(<Shell />);
    await screen.findByTestId("hero");
    await userEvent.click(screen.getByTestId("export-csv"));
    await waitFor(() => expect(writeTextFile).toHaveBeenCalledWith("overview.csv",expect.stringContaining("会话数,1\r\n")));
    expect(invokeMock.mock.calls.filter(([name]) => name === "statistics_summary")).toHaveLength(1);
  });

  it("shares the two section slots and pending results with CSV export", async () => {
    const user = userEvent.setup();
    const daily = deferred<unknown>();
    installInvoke(undefined, undefined, { trends_daily: daily.promise });
    vi.mocked(save).mockResolvedValue("fixture.csv");
    render(<Shell />);
    await screen.findByTestId("hero");
    await user.click(screen.getByTestId("export-csv"));
    const commands = () => invokeMock.mock.calls.map(([name]) => name).filter(name => SECONDARY_COMMANDS.has(name) && name !== "statistics_distribution");
    expect(commands()).toEqual(["trends_daily", "top_sessions"]);
    await act(async () => daily.resolve([{ date: "2026-11-25", total_tokens: 931 }]));
    expect(commands()).toEqual(["trends_daily", "top_sessions"]);
    await waitFor(() => expect(writeTextFile).toHaveBeenCalledWith("fixture.csv", expect.stringContaining("2026-11-25,931,")));
    expect(commands()).toHaveLength(2);
  });

  it("exports the active Sessions filter using the historical cost projection and matching breakdowns", async () => {
    const user = userEvent.setup();
    const rank = deferred<unknown>();
    installInvoke(emptyInteractiveSnapshot({ projects: [projectRow("selected", "Selected project")] }),
      undefined, { top_sessions: rank.promise });
    vi.mocked(save).mockResolvedValue("selected.csv");
    window.history.replaceState(null, "", "#sessions");
    render(<Shell />);
    await screen.findByTestId("session-sort-cost");
    await user.click(screen.getByTestId("range-7d"));
    await user.click(screen.getByTestId("export-csv"));
    await act(async () => rank.resolve(defaultSecondaryPayload("top_sessions")));
    await waitFor(() => expect(writeTextFile).toHaveBeenCalledWith("selected.csv", expect.stringContaining("Selected project")));
    const rankingCalls = invokeMock.mock.calls.filter(([name]) => name === "top_sessions");
    expect(rankingCalls.filter(call => (call[1] as {request:{include_pricing:boolean}}).request.include_pricing)).toHaveLength(2);
    expect(rankingCalls.filter(call => !(call[1] as {request:{include_pricing:boolean}}).request.include_pricing)).toHaveLength(1);
    const core = (lastCall("dashboard_usage")?.[1] as { request: { filter: { since: string } } }).request;
    expect(core.filter.since).toEqual(expect.any(String));
    for (const cmd of ["statistics_summary", "trends_daily", "top_sessions"]) {
      expect(lastCall(cmd)?.[1]).toMatchObject({ request: { filter: core.filter } });
    }
  });

  it("discards a pending export when the applied filter changes", async () => {
    const user = userEvent.setup();
    const rank = deferred<unknown>();
    installInvoke(undefined, undefined, { top_sessions: rank.promise });
    vi.mocked(save).mockResolvedValue("stale.csv");
    render(<Shell />);
    await screen.findByTestId("hero");
    await user.click(screen.getByTestId("export-csv"));
    const pending = (lastCall("top_sessions")?.[1] as { request: { request_id: number } }).request.request_id;
    await user.click(screen.getByTestId("range-7d"));
    expect(lastCall("cancel_queries")?.[1]).toMatchObject({ request: { request_ids: expect.arrayContaining([pending]) } });
    await act(async () => rank.resolve(defaultSecondaryPayload("top_sessions")));
    expect(save).not.toHaveBeenCalled();
    expect(writeTextFile).not.toHaveBeenCalled();
    expect(screen.getByTestId("export-csv")).toBeEnabled();
  });

  it("exports the applied source and cutoff while viewing a temporary calendar drill", async () => {
    const user = userEvent.setup();
    installInvoke();
    vi.mocked(save).mockResolvedValue("calendar.csv");
    window.history.replaceState(null, "", "#records");
    render(<Shell />);
    await user.click(await screen.findByTestId("range-all"));
    await user.selectOptions(document.querySelector("#source-filter")!, "codex");
    await screen.findByTestId("heatmap-date-2026-09-01");
    const global = (lastCall("heatmap")![1] as {request: {filter: Record<string, string>}}).request.filter;
    expect(global).toMatchObject({ source: "codex", as_of: expect.any(String) });
    await user.click(screen.getByTestId("heatmap-date-2026-09-01"));
    await waitFor(() => expect(lastCall("logs")?.[1]).toMatchObject({request: {filter: {since: "2026-09-01"}}}));
    await user.click(screen.getByTestId("export-csv"));
    await waitFor(() => expect(writeTextFile).toHaveBeenCalled());
    for (const command of ["dashboard_usage", "trends_daily", "top_sessions", "statistics_summary"]) {
      expect((lastCall(command)![1] as { request: { filter: unknown } }).request.filter).toEqual(global);
    }
  });

  it("enables CSV only for the current successful filter generation", async () => {
    const user = userEvent.setup();
    installInvoke();
    const original = invokeMock.getMockImplementation()!;
    const week = deferred<InteractiveSnapshot>();
    const month = deferred<InteractiveSnapshot>();
    invokeMock.mockImplementation(async (command, args) => {
      if (command === "statistics_summary") {
        const window = (args as { request: { window: string } }).request.window;
        if (window === "week") return week.promise;
        if (window === "month") return month.promise;
      }
      return original(command, args);
    });
    render(<Shell />);
    await screen.findByTestId("hero");
    const csv = screen.getByTestId("export-csv");
    expect(csv).toBeEnabled();
    await user.click(screen.getByTestId("range-7d"));
    expect(csv).toBeDisabled();
    await user.click(screen.getByTestId("range-30d"));
    await act(async () => week.resolve(emptyInteractiveSnapshot()));
    expect(csv).toBeDisabled();
    await act(async () => month.reject(new Error("query failed")));
    await screen.findByTestId("core-failed");
    expect(csv).toBeDisabled();
    await user.click(screen.getByTestId("range-all"));
    await waitFor(() => expect(csv).toBeEnabled());
  });

  it("opens only overview data on cold start and loads records and quota on explicit navigation", async () => {
    const user = userEvent.setup();
    installInvoke();
    render(<Shell />);
    await screen.findByTestId("hero");
    await waitFor(() => expect(lastCall("statistics_distribution")).toBeDefined());
    for (const command of ["logs", "top_sessions", "session_analysis", "fetch_quota", "activity", "explorer"]) {
      expect(lastCall(command), command).toBeUndefined();
    }
    const records = screen.getByTestId("nav-records");
    records.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(lastCall("logs")).toBeDefined());
    expect(records).toHaveAttribute("aria-current", "location");
    expect(screen.queryByTestId("hero")).toBeNull();
    await user.click(screen.getByTestId("nav-sessions"));
    await waitFor(() => expect(lastCall("top_sessions")).toBeDefined());
    await user.click(screen.getByTestId("nav-overview"));
    expect(lastCall("fetch_quota")).toBeUndefined();
    await user.click(screen.getByTestId("nav-quota"));
    await waitFor(() => expect(lastCall("fetch_quota")).toBeDefined());
  });

  it.each(["missing", "expired"] as const)("keeps an injected quota provider idle throughout statistics (%s cache)", async (cacheState) => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    const user = userEvent.setup();
    installInvoke();
    const original = invokeMock.getMockImplementation()!;
    const provider = vi.fn(() => handleDesktopOpsCommand("fetch_quota", {}));
    let fetchedAt = cacheState === "missing" ? undefined : Date.now() - 86_400_000;
    invokeMock.mockImplementation(async (command, args) => {
      if (command === "job_snapshot") return { job_id: "job-1", status: "completed" };
      if (command !== "fetch_quota") return original(command, args);
      if ((args && "bypassCache" in args && args.bypassCache) || !fetchedAt || Date.now() - fetchedAt > 60_000) {
        fetchedAt = Date.now();
        return provider();
      }
      return handleDesktopOpsCommand("fetch_quota", args);
    });
    render(<Shell />);
    await screen.findByTestId("summary-cards");
    await user.click(screen.getByTestId("nav-records"));
    await screen.findByTestId("logs-panel");
    await user.click(screen.getByTestId("nav-sessions"));
    await screen.findByTestId("session-row-sess-1");
    await user.click(screen.getByTestId("nav-overview"));
    await screen.findByTestId("hero");
    await user.click(screen.getByTestId("range-7d"));
    await user.click(screen.getByTestId("refresh-stats"));
    await user.click(screen.getByTestId("auto-refresh-30000"));
    const beforeTimer = interactiveCalls().length;
    await act(async () => { await vi.advanceTimersByTimeAsync(30_000); });
    expect(interactiveCalls().length).toBeGreaterThan(beforeTimer);
    await user.click(screen.getByTestId("sync-button"));
    await screen.findByTestId("cancel-sync-button");
    const beforeSync = interactiveCalls().length;
    await act(async () => { await vi.advanceTimersByTimeAsync(800); });
    expect(interactiveCalls().length).toBeGreaterThan(beforeSync);
    expect(lastCall("fetch_quota")).toBeUndefined();
    expect(provider).not.toHaveBeenCalled();
    await user.click(screen.getByTestId("nav-quota"));
    await waitFor(() => expect(provider).toHaveBeenCalledTimes(1));
    await user.click(screen.getByTestId("quota-refresh"));
    expect(provider).toHaveBeenCalledTimes(2);
    expect(lastCall("fetch_quota")?.[1]).toMatchObject({ bypassCache: true });
  });

  it("hides hosts when length is 0 or 1 and shows sources; shows hosts at length 2", async () => {
    const user = userEvent.setup();
    window.history.replaceState(null, "", "#status");
    const snapshot = emptyInteractiveSnapshot({ hosts: [] });
    installInvoke(snapshot);
    const { unmount } = render(<Shell />);
    await waitFor(() => expect(screen.getByTestId("sources-panel")).toBeInTheDocument());
    expect(screen.queryByTestId("hosts-panel")).not.toBeInTheDocument();
    unmount();

    installInvoke(emptyInteractiveSnapshot({ hosts: [hostRow("only")] }));
    const second = render(<Shell />);
    await waitFor(() => expect(screen.getByTestId("sources-panel")).toBeInTheDocument());
    expect(screen.queryByTestId("hosts-panel")).not.toBeInTheDocument();
    second.unmount();

    installInvoke(
      emptyInteractiveSnapshot({ hosts: [hostRow("a", "Alpha"), hostRow("b", "Beta")] }),
    );
    render(<Shell />);
    await waitFor(() => expect(screen.getByTestId("hosts-panel")).toBeInTheDocument());
    expect(screen.getByTestId("sources-panel")).toBeInTheDocument();
    await user.click(screen.getByTestId("host-row-b"));
    await waitFor(() => {
      const last = interactiveCalls().at(-1)?.[1] as {
        request: { filter: { host_id?: string } };
      };
      expect(last.request.filter.host_id).toBe("b");
    });
  });

  it("writes project_hash on project click and reloads interactive", async () => {
    window.history.replaceState(null, "", "#status");
    const user = userEvent.setup();
    installInvoke(
      emptyInteractiveSnapshot({
        projects: [projectRow("proj-1", "Alpha")],
      }),
    );
    render(<Shell />);
    await waitFor(() => expect(screen.getByTestId("project-row-proj-1")).toBeInTheDocument());
    await user.click(screen.getByTestId("project-row-proj-1"));
    await waitFor(() => {
      const last = interactiveCalls().at(-1)?.[1] as {
        request: { filter: { project_hash?: string } };
      };
      expect(last.request.filter.project_hash).toBe("proj-1");
    });
  });

  it("loads only the summary and bounded distribution on Overview", async () => {
    installInvoke();
    render(<Shell />);
    await screen.findByTestId("summary-cards");
    await waitFor(() => expect(lastCall("statistics_distribution")).toBeDefined());
    for (const command of ["home_overview_compact","dashboard_usage","trends_daily","logs","top_sessions","fetch_quota"]) {
      expect(lastCall(command)).toBeUndefined();
    }
  });

  it("places the applied custom dates, Token unit and USD basis beside the overview readings", async () => {
    const user = userEvent.setup();
    installInvoke();
    render(<Shell />);
    const custom = await screen.findByTestId("range-custom");
    custom.focus();
    await user.keyboard("{Enter}");
    expect(custom).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByTestId("range-all")).toHaveAttribute("aria-pressed", "false");
    await user.type(screen.getByLabelText(COPY.zh.since), "2026-04-01");
    await user.type(screen.getByLabelText(COPY.zh.until), "2026-04-04");
    await waitFor(() => expect(screen.getByTestId("hero")).toHaveTextContent("2026-04-01 – 2026-04-04"));
    expect(screen.getByTestId("hero")).toHaveTextContent(/12\s*Token/);
    expect(screen.getByTestId("hero")).toHaveTextContent(/USD/);
  });

  it("hides the previous range and retries the selected range after a core query failure", async () => {
    const user = userEvent.setup();
    installInvoke();
    const installed = invokeMock.getMockImplementation()!;
    let failNext = false;
    invokeMock.mockImplementation(async (command, args, options) => {
      if (command === "statistics_summary" && failNext) {
        failNext = false;
        throw new Error("Fixture unavailable");
      }
      return installed(command, args, options);
    });
    render(<Shell />);
    await screen.findByTestId("hero");
    failNext = true;
    await user.click(screen.getByTestId("range-7d"));
    expect(await screen.findByTestId("core-failed")).toHaveTextContent("Fixture unavailable");
    expect(screen.queryByTestId("hero")).toBeNull();
    await user.click(screen.getByRole("button", { name: "重试" }));
    await waitFor(() => expect(screen.queryByTestId("core-failed")).toBeNull());
    expect(screen.getByTestId("range-7d")).toHaveAttribute("aria-pressed", "true");
    expect(interactiveCalls().at(-1)?.[1]).toMatchObject({ request: { window: "week" } });
  });

  it("marks the current section when a keyboard user follows a navigation link", async () => {
    const user = userEvent.setup();
    installInvoke();
    render(<Shell />);
    const overview = screen.getByTestId("nav-overview");
    const quota = screen.getByTestId("nav-quota");
    expect(overview).toHaveAttribute("aria-current", "location");
    quota.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(quota).toHaveAttribute("aria-current", "location"));
    expect(overview).not.toHaveAttribute("aria-current");
    window.history.replaceState(null, "", window.location.pathname);
  });

  it("opens legacy fragments at the owning page and retains its navigation indicator while scrolling", async () => {
    window.history.replaceState(null, "", "#top-sessions");
    installInvoke();
    render(<Shell />);
    await screen.findByTestId("session-row-sess-1");
    const link = screen.getByTestId("nav-sessions");
    link.focus();
    fireEvent(window, new Event("scrollend"));
    expect(link).toHaveAttribute("aria-current", "location");
    expect(link).toHaveFocus();
    expect(lastCall("logs")).toBeUndefined();
  });

  it("switches sidebar copy between zh and en", async () => {
    const user = userEvent.setup();
    installInvoke();
    render(<Shell />);
    await waitFor(() => expect(screen.getByTestId("nav-overview")).toHaveTextContent(COPY.zh.navUsage));
    expect(screen.getByTestId("nav-quota")).toHaveTextContent(COPY.zh.navQuota);
    await user.click(screen.getByTestId("locale-toggle"));
    expect(screen.getByTestId("nav-overview")).toHaveTextContent(COPY.en.navUsage);
    expect(screen.getByTestId("nav-records")).toHaveTextContent(COPY.en.navRecords);
    expect(screen.getByTestId("nav-quota")).toHaveTextContent(COPY.en.navQuota);
  });

  it("starts sync with mapped SyncStartDto and no rebuild", async () => {
    const user = userEvent.setup();
    installInvoke();
    window.history.replaceState(null, "", "#status");
    render(<Shell />);
    await waitFor(() => expect(screen.getByTestId("sync-button")).toBeInTheDocument());
    expect(await screen.findByTestId("sync-center")).toContainElement(screen.getByTestId("sync-center-action"));
    await user.click(screen.getByTestId("range-7d"));
    await user.click(screen.getByTestId("sync-center-action"));
    await waitFor(() => {
      const call = invokeMock.mock.calls.find((entry) => entry[0] === "start_sync");
      expect(call?.[1]).toEqual({ request: { recent_days: 7 } });
      expect(call?.[1]).not.toHaveProperty("rebuild");
      expect((call?.[1] as { request: object }).request).not.toHaveProperty("rebuild");
    });
  });

  it.each(["2026-09-01T10:00:01Z", "2026-09-01T10:00:02Z"])(
    "shows the newer external failure starting at %s after a completed local job", async (externalStart) => {
      const user = userEvent.setup();
      const snapshot = emptyInteractiveSnapshot();
      installInvoke(snapshot);
      const original = invokeMock.getMockImplementation()!;
      invokeMock.mockImplementation((command, args) => command === "start_sync"
        ? Promise.resolve({ job_id: "local", status: "completed", started_at: "2026-09-01T10:00:00Z",
            finished_at: "2026-09-01T10:00:01Z", error: null, summary: null })
        : original(command, args));
      window.history.replaceState(null, "", "#status");
      render(<Shell />);
      await user.click(await screen.findByTestId("sync-center-action"));
      await waitFor(() => expect(screen.getByTestId("status-label")).toHaveTextContent(COPY.zh.statusCompleted));
      const later = { command: "sync", status: "failed", started_at: externalStart,
        finished_at: "2026-09-01T10:00:03Z", error_key: "syncCenter.reason.lastRunFailed" };
      snapshot.sync_command_center.last_run = later;
      snapshot.diagnostics.recent_failures = [{ ...later, id: 99, summary: null, error: "Synthetic external failure" }];
      await user.click(screen.getByTestId("range-7d"));
      await waitFor(() => expect(screen.getByTestId("status-label")).toHaveTextContent(COPY.zh.statusFailed));
      expect(screen.getByTestId("sync-center")).toHaveTextContent(later.finished_at);
      expect(screen.getByTestId("diagnostics")).toHaveTextContent("Synthetic external failure");
    },
  );

  it("shows root_dir in the sidebar", async () => {
    installInvoke();
    render(<Shell />);
    await waitFor(() =>
      expect(screen.getByTestId("root-dir")).toHaveTextContent("C:\\tmp\\llmusage-home"),
    );
  });

  it("cancels a running job through cancel_job", async () => {
    const user = userEvent.setup();
    installInvoke();
    window.history.replaceState(null, "", "#status");
    render(<Shell />);
    await waitFor(() => expect(screen.getByTestId("sync-button")).toBeInTheDocument());
    await user.click(screen.getByTestId("sync-button"));
    await waitFor(() => expect(screen.getByTestId("cancel-sync-button")).toBeInTheDocument());
    expect(screen.getByTestId("sync-running")).toBeInTheDocument();
    await user.click(screen.getByTestId("cancel-sync-button"));
    await waitFor(() => {
      expect(invokeMock).toHaveBeenCalledWith("cancel_job", { id: "job-1" });
    });
  });

  it.each([false, true])("clears a recovered status error and preserves a cancel error (%s)", async (cancelFails) => {
    const user = userEvent.setup();
    const completion = deferred<void>();
    let polls = 0;
    installInvoke();
    const original = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation(async (command, args) => {
      if (command === "cancel_job") throw new Error("Cancellation rejected");
      if (command === "job_snapshot") {
        if (++polls === 1) throw new Error("Status unavailable");
        await completion.promise;
        return { job_id: "job-1", status: "completed", finished_at: "2026-09-04T00:00:01Z" };
      }
      return original(command, args);
    });
    window.history.replaceState(null, "", "#status");
    render(<Shell />);
    const action = await screen.findByTestId("sync-center-action");
    await user.click(action);
    expect(await screen.findByText("Status unavailable", {}, { timeout: 3000 })).toBeVisible();
    if (cancelFails) {
      await user.click(action);
      expect(await screen.findByText("Cancellation rejected")).toBeVisible();
    }
    completion.resolve();
    await waitFor(() => expect(screen.getByTestId("status-label")).toHaveTextContent(COPY.zh.statusCompleted),
      { timeout: 3000 });
    expect(screen.queryByText("Status unavailable")).not.toBeInTheDocument();
    if (cancelFails) expect(screen.getByText("Cancellation rejected")).toBeVisible();
  });

  it("keeps the sync action reachable during IPC and respects a later focus move", async () => {
    const user = userEvent.setup();
    const starting = deferred<void>();
    const cancelling = deferred<boolean>();
    installInvoke();
    const original = invokeMock.getMockImplementation()!;
    invokeMock.mockImplementation(async (command, args) => {
      if (command === "start_sync") await starting.promise;
      if (command === "cancel_job") return cancelling.promise;
      return original(command, args);
    });
    window.history.replaceState(null, "", "#status");
    render(<Shell />);
    const action = await screen.findByTestId("sync-center-action");
    action.focus();
    await user.keyboard("{Enter}{Enter}");
    expect(action).toHaveAttribute("aria-disabled", "true");
    expect(action).toBeEnabled();
    expect(action).toHaveFocus();
    expect(invokeMock.mock.calls.filter(([command]) => command === "start_sync")).toHaveLength(1);
    starting.resolve();
    await waitFor(() => expect(action).toHaveTextContent(COPY.zh.cancelSync));
    expect(action).toHaveFocus();
    await user.keyboard("{Enter}{Enter}");
    expect(invokeMock.mock.calls.filter(([command]) => command === "cancel_job")).toHaveLength(1);
    expect(action).toHaveFocus();
    await user.tab();
    const next = document.activeElement;
    expect(next).not.toBe(action);
    cancelling.resolve(true);
    await waitFor(() => expect(screen.getByTestId("sync-running")).toHaveTextContent(COPY.zh.statusCancelling));
    expect(document.activeElement).toBe(next);
  });

  it("shows lock_busy with holder and disables sync", async () => {
    installInvoke(
      emptyInteractiveSnapshot(),
      runtimeInfo({
        lock: {
          holder_pid: 9,
          holder_kind: "cli",
          acquired_at: "t",
          lease_expires_at: "t2",
          updated_at: "t",
        },
      }),
    );
    window.history.replaceState(null, "", "#status");
    render(<Shell />);
    await waitFor(() => expect(screen.getByTestId("sync-button")).toBeDisabled());
    await waitFor(() => expect(screen.getByTestId("status-panel")).toHaveAttribute("data-status", "lock_busy"));
    expect(screen.getByTestId("status-label")).toHaveTextContent("cli:9@t");
    expect(screen.getByTestId("sync-lock-busy")).toHaveTextContent("cli:9@t");
  });

  it("shows lock_lost alert and stops writes", async () => {
    const user = userEvent.setup();
    invokeMock.mockImplementation(async (command: string, args?: unknown) => {
      const ops = handleDesktopOpsCommand(command, args);
      if (ops !== undefined) {
        return ops;
      }
      if (command === "runtime_info") {
        return runtimeInfo();
      }
      if (command === "statistics_summary") return statisticsSummary;
      if (command === "statistics_distribution") return distribution;
      if (command === "dashboard_usage" || command === "dashboard_interactive") {
        return emptyInteractiveSnapshot();
      }
      if (command === "cancel_queries") {
        return null;
      }
      if (command === "start_sync") {
        throw { code: "lock_lost", message: "worker lock lost" };
      }
      if (SECONDARY_COMMANDS.has(command)) {
        return defaultSecondaryPayload(command === "home_overview_compact" ? "home_overview" : command);
      }
      throw new Error(`unexpected command ${command}`);
    });
    window.history.replaceState(null, "", "#status");
    render(<Shell />);
    await waitFor(() => expect(screen.getByTestId("sync-button")).toBeInTheDocument());
    await user.click(screen.getByTestId("sync-button"));
    await waitFor(() => expect(screen.getByTestId("lock-lost-alert")).toBeInTheDocument());
    expect(screen.getByTestId("status-panel")).toHaveAttribute("data-status", "lock_lost");
    expect(screen.getByTestId("sync-button")).toBeDisabled();
  });

  it("renders the summary while the distribution is pending and retries a failed distribution", async () => {
    const delayed = deferred<unknown>();
    installInvoke(undefined,undefined,{statistics_distribution:delayed.promise});
    const original = invokeMock.getMockImplementation()!;
    let retried = false;
    invokeMock.mockImplementation((command,args) => command === "statistics_distribution" && retried
      ? Promise.resolve(distribution) : original(command,args));
    render(<Shell />);
    expect(await screen.findByTestId("hero")).toHaveTextContent(/12\s*Token/);
    await waitFor(() => expect(lastCall("statistics_distribution")).toBeDefined());
    await act(async () => delayed.reject(new Error("temporarily unavailable")));
    const retry = await screen.findByRole("button",{name:"重试"});
    retried = true;
    await userEvent.click(retry);
    await screen.findByText("当前范围没有用量记录。");
    expect(lastCall("dashboard_usage")).toBeUndefined();
  });

  it("keeps other secondary sections when one section fails", async () => {
    invokeMock.mockImplementation(async (command: string, args?: unknown) => {
      const ops = handleDesktopOpsCommand(command, args);
      if (ops !== undefined) {
        return ops;
      }
      if (command === "runtime_info") {
        return runtimeInfo();
      }
      if (command === "statistics_summary") return statisticsSummary;
      if (command === "statistics_distribution") return distribution;
      if (command === "dashboard_usage" || command === "dashboard_interactive") {
        return emptyInteractiveSnapshot();
      }
      if (command === "cancel_queries") {
        return null;
      }
      if (command === "tools") {
        throw { code: "timeout", message: "tools timed out" };
      }
      if (SECONDARY_COMMANDS.has(command)) {
        return defaultSecondaryPayload(command === "home_overview_compact" ? "home_overview" : command);
      }
      throw new Error(`unexpected command ${command}`);
    });
    window.history.replaceState(null, "", "#behavior");
    render(<Shell />);
    await waitFor(() => expect(screen.getByTestId("tools-panel")).toHaveAttribute("data-support", "degraded"));
    expect(screen.getByTestId("activity-panel")).toHaveAttribute("data-support", "normalized");

  });

  it("cancels pending secondary request_ids when the range changes", async () => {
    const user = userEvent.setup();
    const pending = deferred<typeof distribution>();
    installInvoke(undefined, undefined, { statistics_distribution: pending.promise });
    render(<Shell />);
    await waitFor(() => {
      const secondary = invokeMock.mock.calls.filter((call) =>
        SECONDARY_COMMANDS.has(String(call[0])),
      );
      expect(new Set(secondary.map((call) => call[0]))).toEqual(new Set(["statistics_distribution"]));
    });
    const secondaryIds = invokeMock.mock.calls
      .filter((call) => SECONDARY_COMMANDS.has(String(call[0])))
      .map((call) => (call[1] as { request: { request_id: number } }).request.request_id);
    const before = invokeMock.mock.calls.length;
    await user.click(screen.getByTestId("range-7d"));
    await waitFor(() => {
      const cancel = invokeMock.mock.calls
        .slice(before)
        .find((call) => call[0] === "cancel_queries");
      expect(cancel).toBeTruthy();
      const ids = (cancel?.[1] as { request: { request_ids: number[] } }).request.request_ids;
      expect(ids).toEqual(expect.arrayContaining(secondaryIds));
    });
    await act(async () => pending.resolve(distribution));
  });

  it("reloads only explorer when an explorer control changes", async () => {
    const user = userEvent.setup();
    installInvoke();
    window.history.replaceState(null, "", "#explorer");
    render(<Shell />);
    await waitFor(() => expect(screen.getByTestId("explorer-panel")).toHaveAttribute("data-state", "ready"));
    const before = invokeMock.mock.calls.length;
    await user.selectOptions(screen.getByTestId("explorer-metric"), "calls");
    await waitFor(() => {
      const after = invokeMock.mock.calls.slice(before);
      const names = after.map((call) => call[0]).filter((name) => name !== "cancel_queries");
      expect(names).toEqual(["explorer"]);
    });
    const request = (lastCall("explorer")?.[1] as { request: { metric: string; include_non_tool: boolean } })
      .request;
    expect(request.metric).toBe("calls");
  });

  it("replaces the old ranking with a loading state while a new Explorer query is pending", async () => {
    const user = userEvent.setup();
    const ranking = emptyExplorer({
      rows: [{ key: "old-model", label: "Old model", value: 42, share: 1, is_other: false }],
    });
    installInvoke(undefined, undefined, { explorer: ranking });
    window.history.replaceState(null, "", "#explorer");
    render(<Shell />);
    await screen.findByText("Old model");
    const next = deferred<unknown>();
    invokeMock.mockImplementationOnce(() => next.promise);
    await user.selectOptions(screen.getByTestId("explorer-metric"), "calls");
    expect(screen.getByTestId("explorer-panel")).toHaveAttribute("data-state", "loading");
    expect(screen.queryByText("Old model")).toBeNull();
    expect(screen.getByTestId("explorer-metric")).toHaveFocus();
    next.resolve({ ...ranking, rows: [{ key: "new", label: "New ranking", value: 2, share: 1, is_other: false }] });
    await screen.findByText("New ranking");
  });

  it("sends include_non_tool false on the explorer DTO", async () => {
    const user = userEvent.setup();
    installInvoke();
    window.history.replaceState(null, "", "#explorer");
    render(<Shell />);
    await waitFor(() => expect(screen.getByTestId("explorer-panel")).toHaveAttribute("data-state", "ready"));
    expect(screen.getByTestId("explorer-include-non-tool")).toBeChecked();
    const before = invokeMock.mock.calls.length;
    await user.click(screen.getByTestId("explorer-include-non-tool"));
    await waitFor(() => {
      const after = invokeMock.mock.calls.slice(before);
      expect(after.map((call) => call[0]).filter((name) => name !== "cancel_queries")).toEqual(["explorer"]);
    });
    const request = (lastCall("explorer")?.[1] as { request: { include_non_tool: boolean } }).request;
    expect(request.include_non_tool).toBe(false);
  });

  it("drills into a heatmap day and restores the previous range with a second Enter", async () => {
    const user = userEvent.setup();
    installInvoke();
    window.history.replaceState(null, "", "#records");
    render(<Shell />);
    await waitFor(() => expect(screen.getByTestId("heatmap-date-2026-09-01")).toBeInTheDocument());
    act(() => screen.getByTestId("heatmap-date-2026-09-01").focus());
    await user.keyboard("{Enter}");
    await waitFor(() => {
      const last = lastCall("heatmap")?.[1] as {
        request: { filter: { since?: string; until?: string } };
      };
      expect(last.request.filter.since).toBe("2026-09-01");
      expect(last.request.filter.until).toBe("2026-09-01");
    });
    expect(screen.getByTestId("range-custom")).toHaveClass("active");
    await waitFor(() => expect(screen.getByTestId("heatmap-date-2026-09-01")).toHaveFocus());
    await user.keyboard("{Enter}");
    await waitFor(() => {
      const last = lastCall("heatmap")?.[1] as { request: { filter: { since?: string; until?: string } } };
      expect(last.request.filter.since).toBeUndefined();
      expect(last.request.filter.until).toBeUndefined();
    });
  });

  it("restores the ranking metric, dimension and focused model after undoing a Records drill", async () => {
    const user = userEvent.setup();
    const metrics = { total_tokens: 139, event_count: 6, priced_records: 0, cost_usd: null };
    installInvoke(undefined, undefined, { statistics_distribution: {
      periods: [{ ...metrics, label: "2026-10", unit: "month", since: "2026-10-01", until: "2026-10-31",
        start_at: "2026-10-01T00:00:00Z", end_at: "2026-11-01T00:00:00Z" }],
      models: [{ ...metrics, name: "gpt-5" }], sources: [{ ...metrics, name: "codex" }],
    } });
    window.history.replaceState(null, "", "#records");
    render(<Shell />);
    await user.click(await screen.findByRole("button", { name: /gpt-5/ }));
    await user.click(screen.getByRole("button", { name: "记录数" }));
    await user.click(screen.getByRole("button", { name: "来源" }));
    await screen.findByRole("button", { name: /codex/ });
    await user.click(screen.getAllByRole("button", { name: "撤销下钻" })[0]);
    await waitFor(() => expect(screen.getByRole("button", { name: /gpt-5/ })).toHaveFocus());
    expect(document.querySelector("[data-metric=tokens]")).toHaveAttribute("aria-pressed", "true");
    expect(document.querySelector("[data-split=model]")).toHaveAttribute("aria-pressed", "true");
  });

  it("applies a toolbar edit to the original selection after a calendar drill", async () => {
    const user = userEvent.setup();
    installInvoke();
    window.history.replaceState(null, "", "#records");
    render(<Shell />);
    await user.click(await screen.findByTestId("heatmap-date-2026-09-01"));
    await waitFor(() => expect(screen.getByTestId("range-custom")).toHaveClass("active"));
    await user.selectOptions(document.querySelector("#source-filter")!, "codex");
    await waitFor(() => {
      const { request } = lastCall("heatmap")?.[1] as { request: { filter: { source?: string; since?: string } } };
      expect(request.filter.source).toBe("codex");
      expect(request.filter.since).toBeUndefined();
    });
    expect(document.querySelector(".record-drill")).toBeNull();
  });

  it("emits a logs intent with the session key when a session row is clicked", async () => {
    const user = userEvent.setup();
    const seen: unknown[] = [];
    const handler = (event: Event) => {
      seen.push((event as CustomEvent).detail);
    };
    window.addEventListener(LOGS_NAVIGATE_EVENT, handler);
    installInvoke();
    window.history.replaceState(null, "", "#sessions");
    render(<Shell />);
    await waitFor(() => expect(screen.getByTestId("session-row-sess-1")).toBeInTheDocument());
    await user.click(screen.getByTestId("session-row-sess-1"));
    expect(seen).toEqual([{ session: "sess-1" }]);
    await user.click(await screen.findByRole("button", {name:COPY.zh.rankBack}));
    await waitFor(() => expect(screen.getByTestId("session-row-sess-1")).toHaveFocus());
    window.removeEventListener(LOGS_NAVIGATE_EVENT, handler);
  });

  it("drops stale secondary heatmap results after a newer generation", async () => {
    const firstHeatmap = deferred<unknown>();
    let heatmapCalls = 0;
    invokeMock.mockImplementation(async (command: string, args?: unknown) => {
      const ops = handleDesktopOpsCommand(command, args);
      if (ops !== undefined) {
        return ops;
      }
      if (command === "runtime_info") {
        return runtimeInfo();
      }
      if (command === "statistics_summary") return statisticsSummary;
      if (command === "statistics_distribution") return distribution;
      if (command === "dashboard_usage" || command === "dashboard_interactive") {
        return emptyInteractiveSnapshot();
      }
      if (command === "cancel_queries") {
        return null;
      }
      if (command === "heatmap") {
        heatmapCalls += 1;
        if (heatmapCalls === 1) {
          return firstHeatmap.promise;
        }
        return [{ date: "2026-08-01", event_count: 1, total_tokens: 5 }];
      }
      if (SECONDARY_COMMANDS.has(command)) {
        return defaultSecondaryPayload(command === "home_overview_compact" ? "home_overview" : command);
      }
      throw new Error(`unexpected command ${command}`);
    });
    const user = userEvent.setup();
    window.history.replaceState(null, "", "#records");
    render(<Shell />);
    await waitFor(() => expect(screen.getByTestId("core-blocks")).toBeInTheDocument());
    await waitFor(() => expect(heatmapCalls).toBeGreaterThan(0));
    await user.click(screen.getByTestId("range-7d"));
    await waitFor(() => expect(heatmapCalls).toBeGreaterThan(1));
    firstHeatmap.resolve([{ date: "2026-01-01", event_count: 9, total_tokens: 9 }]);
    await waitFor(() => expect(screen.getByTestId("heatmap-date-2026-08-01")).toBeInTheDocument());
    expect(screen.queryByTestId("heatmap-date-2026-01-01")).not.toBeInTheDocument();
  });

  it("opens the ranked session and keeps it cleared after returning to the Logs link", async () => {
    const user = userEvent.setup();
    installInvoke();
    window.history.replaceState(null, "", "#sessions");
    render(<Shell />);
    await waitFor(() => expect(screen.getByTestId("session-row-sess-1")).toBeInTheDocument());
    await user.click(screen.getByTestId("session-row-sess-1"));
    await waitFor(() => {
      const logsCalls = invokeMock.mock.calls.filter((call) => call[0] === "logs");
      const withSession = logsCalls.find(
        (call) => (call[1] as { request: { filter: {canonical_session?: string} } }).request.filter.canonical_session === "sess-1",
      );
      expect(withSession).toBeTruthy();
      expect((withSession?.[1] as { request: { page_size: number } }).request.page_size).toBe(20);
    });
    await user.click(screen.getByTestId("logs-clear-session"));
    expect(lastCall("logs")?.[1]).toMatchObject({ request: { session: null } });
    await user.click(screen.getByTestId("nav-overview"));
    await screen.findByTestId("hero");
    await act(async () => { window.location.hash = "logs"; });
    await screen.findByTestId("logs-panel");
    expect(screen.queryByTestId("logs-session-filter")).toBeNull();
    expect(lastCall("logs")?.[1]).toMatchObject({ request: { session: null } });
  });

  it("restores theme, locale, refresh interval, and filter from load_prefs", async () => {
    invokeMock.mockImplementation(async (command: string, args?: unknown) => {
      const ops = handleDesktopOpsCommand(command, args);
      if (command === "load_prefs") {
        return {
          theme: "light",
          locale: "en",
          auto_refresh_ms: 60_000,
          filter: {
            source: "codex",
            model: null,
            since: null,
            until: null,
            project_hash: null,
            host_id: null,
            timezone: null,
          },
          window: "week",
          range_preset: "7d",
        };
      }
      if (ops !== undefined) {
        return ops;
      }
      if (command === "runtime_info") {
        return runtimeInfo();
      }
      if (command === "statistics_summary") return statisticsSummary;
      if (command === "statistics_distribution") return distribution;
      if (command === "dashboard_usage" || command === "dashboard_interactive") {
        return emptyInteractiveSnapshot();
      }
      if (command === "cancel_queries") {
        return null;
      }
      if (SECONDARY_COMMANDS.has(command)) {
        return defaultSecondaryPayload(command === "home_overview_compact" ? "home_overview" : command);
      }
      throw new Error(`unexpected command ${command}`);
    });
    render(<Shell />);
    await waitFor(() => expect(document.documentElement.getAttribute("data-theme")).toBe("light"));
    await waitFor(() => expect(screen.getByTestId("nav-overview")).toHaveTextContent(COPY.en.navUsage));
    await waitFor(() => expect(screen.getByTestId("auto-refresh-60000")).toHaveClass("active"));
    await waitFor(() => expect(screen.getByTestId("range-7d")).toHaveClass("active"));
    await waitFor(() => {
      const last = interactiveCalls().at(-1)?.[1] as { request: { window: string; filter: { source?: string } } };
      expect(last.request.window).toBe("week");
      expect(last.request.filter.source).toBe("codex");
    });
  });

  it("keeps the core snapshot when fetch_quota fails", async () => {
    invokeMock.mockImplementation(async (command: string, args?: unknown) => {
      if (command === "fetch_quota") {
        throw { code: "error", message: "quota down" };
      }
      const ops = handleDesktopOpsCommand(command, args);
      if (ops !== undefined) {
        return ops;
      }
      if (command === "runtime_info") {
        return runtimeInfo();
      }
      if (command === "statistics_summary") return statisticsSummary;
      if (command === "statistics_distribution") return distribution;
      if (command === "dashboard_usage" || command === "dashboard_interactive") {
        return emptyInteractiveSnapshot();
      }
      if (command === "cancel_queries") {
        return null;
      }
      if (SECONDARY_COMMANDS.has(command)) {
        return defaultSecondaryPayload(command === "home_overview_compact" ? "home_overview" : command);
      }
      throw new Error(`unexpected command ${command}`);
    });
    const user = userEvent.setup();
    render(<Shell />);
    await screen.findByTestId("overview-panel");
    const before = interactiveCalls().length;
    await user.click(screen.getByTestId("nav-quota"));
    expect(await screen.findByTestId("quota-error")).toHaveTextContent("quota down");
    expect(interactiveCalls()).toHaveLength(before);
    await user.click(screen.getByTestId("nav-overview"));
    await screen.findByTestId("overview-panel");
    expect(screen.queryByTestId("quota-error")).toBeNull();

  });
});
