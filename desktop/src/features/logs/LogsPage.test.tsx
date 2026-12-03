import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { invoke } from "@tauri-apps/api/core";
import { describe, expect, it, vi } from "vitest";
import { COPY } from "../../app/i18n";
import { createSectionQueue } from "../../app/secondary";

import { logRecord } from "../../test/fixtures";
import { LOGS_PAGE_SIZE, LogsPage } from "./LogsPage";

const invokeMock = vi.mocked(invoke);

function pageRecords(start: number, count: number) {
  return Array.from({ length: count }, (_, index) =>
    logRecord(`ev-${String(start + index).padStart(2, "0")}`, {
      event_at: `2026-09-01T00:${String(start + index).padStart(2, "0")}:00Z`,
    }),
  );
}

function logsRequest(call: unknown[] | undefined) {
  return (call?.[1] as { request: Record<string, unknown> }).request;
}

describe("LogsPage", () => {
  it("distinguishes unpriced rows and measured zero, explains retained channels and retries a failed page", async () => {
    const user = userEvent.setup();
    let attempts = 0;
    invokeMock.mockImplementation(async (command, args) => {
      if (command === "cancel_queries") return;
      const { request } = args as { request: { event_key?: string } };
      if (request.event_key) return { records: [], next_cursor: null };
      if (++attempts === 1) throw new Error("temporary read error");
      return { records: [
        { ...logRecord("missing"), pricing_status: "unpriced", reasoning_output_tokens: 19 },
        { ...logRecord("known"), pricing_status: "static", cost_usd: 0 },
      ], next_cursor: null };
    });
    render(<LogsPage query={{state: { range: "all" }, filter: {}}} schedule={createSectionQueue()} session="" onClearSession={() => {}} copy={COPY.en} />);
    await user.click(await screen.findByRole("button", { name: "Retry" }));
    expect(await screen.findByTestId("logs-row-missing")).toHaveTextContent(/unpriced/i);
    expect(screen.getByTestId("logs-row-missing")).not.toHaveTextContent("$0");
    expect(screen.getByTestId("logs-row-known")).toHaveTextContent("$0.00");
    await user.click(screen.getByTestId("logs-row-missing"));
    expect(screen.getByTestId("logs-raw-missing")).toHaveTextContent(/reasoning.*19/i);
    expect(screen.getByText(/end of records/i)).toBeVisible();
  });

  it("sends the session jump payload, page_size 20, cursor paging, and raw only on expand", async () => {
    const user = userEvent.setup();
    const first = pageRecords(1, 20);
    const second = pageRecords(21, 3);
    invokeMock.mockImplementation(async (command: string, args?: unknown) => {
      if (command === "cancel_queries") return null;
      if (command !== "logs") {
        throw new Error(`unexpected ${command}`);
      }
      const request = (args as { request: Record<string, unknown> }).request;
      if (request.event_key) {
        return {
          records: [
            logRecord(String(request.event_key), {
              raw_json: request.event_key === "ev-21" ? `{"event_key":"${request.event_key}"}` : null,
            }),
          ],
          next_cursor: null,
        };
      }
      if (request.cursor === "cursor-2") {
        return { records: second, next_cursor: null };
      }
      return { records: first, next_cursor: "cursor-2" };
    });

    const dates = { since: "2026-04-01", until: "2026-04-04", source: "codex" };
    const cutoff = "2026-04-04T12:00:00Z";
    const query = {
      state: { range: "custom" as const, ...dates, asOf: cutoff },
      filter: { ...dates, as_of: cutoff },
    };
    const clear = vi.fn();
    const schedule = createSectionQueue();
    const { rerender } = render(<LogsPage query={query} schedule={schedule} session="" onClearSession={clear} copy={COPY.zh} />);
    await waitFor(() => expect(screen.getByTestId("logs-row-ev-01")).toBeInTheDocument());

    const firstCall = logsRequest(invokeMock.mock.calls[0]);
    expect(firstCall.page_size).toBe(LOGS_PAGE_SIZE);
    expect(firstCall.page_size).toBe(20);
    expect(firstCall.include_raw_json).toBe(false);
    expect(firstCall.session ?? null).toBeNull();
    expect(firstCall.event_key ?? null).toBeNull();

    rerender(<LogsPage query={query} schedule={schedule} session="codex:sky-session-a" onClearSession={clear} copy={COPY.zh} />);
    await waitFor(() => {
      const last = logsRequest(invokeMock.mock.calls.at(-1));
      expect(last.session).toBe("codex:sky-session-a");
      expect(last.page_size).toBe(20);
      expect(last.include_raw_json).toBe(false);
    });
    expect(screen.getByTestId("logs-session-filter")).toHaveTextContent("codex:sky-session-a");

    await waitFor(() => expect(screen.getByTestId("logs-next")).toBeInTheDocument());
    const beforeNext = invokeMock.mock.calls.length;
    await user.click(screen.getByTestId("logs-next"));
    await waitFor(() => expect(screen.getByTestId("logs-row-ev-21")).toBeInTheDocument());
    expect(screen.getByTestId("logs-row-ev-21")).toHaveFocus();
    const nextRequest = logsRequest(invokeMock.mock.calls[beforeNext]);
    expect(nextRequest.cursor).toBe("cursor-2");
    expect(nextRequest.page_size).toBe(20);
    expect(nextRequest.include_raw_json).toBe(false);
    expect(second[0]?.event_key).not.toBe(first[19]?.event_key);
    expect(screen.queryByTestId("logs-row-ev-01")).not.toBeInTheDocument();

    const refreshedCutoff = "2026-04-04T13:03:00Z";
    const refreshed = {
      state: { ...query.state, asOf: refreshedCutoff },
      filter: { ...query.filter, as_of: refreshedCutoff },
    };
    rerender(<LogsPage query={refreshed} schedule={schedule} session="codex:sky-session-a" onClearSession={clear} copy={COPY.zh} />);
    await user.click(screen.getByTestId("logs-row-ev-21"));
    await waitFor(() => expect(screen.getByTestId("logs-raw-ev-21")).toBeInTheDocument());
    const expandRequest = logsRequest(
      invokeMock.mock.calls.find(
        (call) => (call[1] as { request: { event_key?: string } }).request.event_key === "ev-21",
      ),
    );
    expect(expandRequest.event_key).toBe("ev-21");
    expect(expandRequest.include_raw_json).toBe(true);
    expect(expandRequest.filter).toMatchObject({ as_of: cutoff });
    expect(expandRequest.page_size).toBe(20);
    expect(screen.getByTestId("logs-raw-ev-21")).toHaveTextContent('{"event_key":"ev-21"}');

    await user.keyboard("{Enter}");
    expect(screen.queryByTestId("logs-raw-ev-21")).not.toBeInTheDocument();
    await user.click(screen.getByTestId("logs-row-ev-22"));
    await waitFor(() => expect(screen.getByTestId("logs-raw-ev-22")).toHaveTextContent(COPY.zh.logsRawUnavailable));
    await user.click(screen.getByTestId("logs-clear-session"));
    expect(clear).toHaveBeenCalledOnce();
    rerender(<LogsPage query={query} schedule={schedule} session="" onClearSession={clear} copy={COPY.zh} />);
    await waitFor(() => expect(screen.queryByTestId("logs-session-filter")).not.toBeInTheDocument());
    const cleared = logsRequest(invokeMock.mock.calls.at(-1));
    expect(cleared.session).toBeNull();
    expect(cleared.filter).toMatchObject({ since: "2026-04-01", until: "2026-04-04", source: "codex" });

    for (const call of invokeMock.mock.calls.filter(([command]) => command === "logs")) {
      expect(logsRequest(call).page_size).toBe(20);
    }
  });
});
