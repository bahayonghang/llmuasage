import { describe, expect, it, vi } from "vitest";
import {
  DEFAULT_EXPLORER_QUERY,
  PAGE_SECTIONS,
  applyHeatmapDateClick,
  createSecondaryLoaders,
  createSectionQueue,
  toExplorerDto,
} from "./secondary";

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

describe("section scheduling", () => {
  it("joins identical pending work, frees a failed slot and allows a retry", async () => {
    const schedule = createSectionQueue();
    const first = deferred<string>();
    const second = deferred<string>();
    const third = vi.fn(async () => "third");
    const one = schedule("1:home", () => first.promise);
    expect(schedule("1:home", () => { throw new Error("duplicate"); })).toBe(one);
    const two = schedule("1:daily", () => second.promise);
    const three = schedule("1:rank", third);
    expect(third).not.toHaveBeenCalled();
    first.reject(new Error("home failed"));
    await expect(one).rejects.toThrow("home failed");
    await expect(three).resolves.toBe("third");
    await expect(schedule("1:home", async () => "retry")).resolves.toBe("retry");
    second.resolve("daily");
    await expect(two).resolves.toBe("daily");
  });

  it("allocates unique IPC IDs only for queries that are still active when a slot opens", async () => {
    const schedule = createSectionQueue();
    const gate = deferred<unknown>();
    const invoke = vi.fn(async () => gate.promise);
    const ids: number[] = [];
    let current = true;
    const loaders = createSecondaryLoaders({
      filter: {}, explorer: DEFAULT_EXPLORER_QUERY, sessionsSort: "tokens",
      invokeCommand: invoke as never, onRequestId: (id) => ids.push(id), isCurrent: () => current,
    });
    const done = Promise.all(PAGE_SECTIONS.sessions.map(key => schedule(key, loaders[key])));
    expect(ids).toEqual([1, 2]);
    current = false;
    gate.resolve([]);
    await done;
    expect(invoke).toHaveBeenCalledTimes(2);
    expect(ids).toEqual([1, 2]);
  });
});

describe("applyHeatmapDateClick", () => {
  it("sets custom since=until and restores the previous range on the second click", () => {
    const current = { range: "7d" as const, window: "week", source: "codex" };
    const first = applyHeatmapDateClick(current, { date: null, previous: null }, "2026-09-01");
    expect(first.filter).toEqual({
      parentRange: "7d",
      range: "custom",
      window: "week",
      source: "codex",
      since: "2026-09-01",
      until: "2026-09-01",
    });
    expect(first.drill.date).toBe("2026-09-01");
    const second = applyHeatmapDateClick(first.filter, first.drill, "2026-09-01");
    expect(second.filter).toEqual(current);
    expect(second.drill).toEqual({ date: null, previous: null });
  });
});

describe("toExplorerDto", () => {
  it("sends include_non_tool false as a boolean field", () => {
    const dto = toExplorerDto(
      { source: "codex" },
      9,
      { ...DEFAULT_EXPLORER_QUERY, include_non_tool: false, session_id: "" },
    );
    expect(dto.include_non_tool).toBe(false);
    expect(dto.session_id).toBeUndefined();
    expect(dto.request_id).toBe(9);
  });
});
