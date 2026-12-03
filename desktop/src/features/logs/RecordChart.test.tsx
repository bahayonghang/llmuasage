import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { invoke } from "@tauri-apps/api/core";
import { expect, it, vi } from "vitest";
import { createSectionQueue } from "../../app/secondary";
import { useState } from "react";
import { RecordChart, type RecordChartView } from "./RecordChart";

it("changes dimension while a returned model series has more members than the source ranking", async () => {
  const value = {total_tokens: 2, event_count: 1, priced_records: 0, cost_usd: null};
  const period = {...value, label: "2026-11-01", unit: "day", since: "2026-11-01", until: "2026-11-01"};
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command !== "statistics_distribution") return;
    const request = (args as {request: {split: string}}).request;
    return { periods: [period], sources: [{...value,name:"Codex"}], models: ["A","B"].map(name=>({...value,name})),
      series: [{...value, period:0, rank:request.split==="model" ? 1 : 0}] };
  });
  const schedule = createSectionQueue();
  function Chart() {
    const [view, setView] = useState<RecordChartView>({ metric: "tokens", split: "model" });
    return <RecordChart filter={{}} schedule={schedule} locale="en" trail={[]} view={view} onViewChange={setView} onDrill={() => {}} onUndo={() => {}} />;
  }
  render(<Chart />);
  await screen.findByRole("heading", {name:"Model · ranking"});
  await userEvent.click(screen.getByRole("button", {name:"Source"}));
  await screen.findByRole("heading", {name:"Source · ranking"});
  expect(screen.getByRole("button", {name:/^Codex/})).toBeVisible();
});

it.each(["2026-11-02T12:00:00.001Z", "2026-11-02T12:00:00.000000001Z"])(
  "keeps a clipped final time bucket keyboard accessible through its exact endpoint %s", async end => {
    const metrics = { total_tokens: 8, event_count: 1, priced_records: 0, cost_usd: null };
    const first = { ...metrics, unit: "hour", label: "2026-11-01T12:00:00+00:00", since: "2026-11-01", until: "2026-11-01",
      start_at: "2026-11-01T12:00:00.001Z", end_at: "2026-11-01T13:00:00Z" };
    const last = { ...first, label: "2026-11-02T12:00:00+00:00", since: "2026-11-02", until: "2026-11-02",
      start_at: "2026-11-02T12:00:00Z", end_at: end };
    vi.mocked(invoke).mockResolvedValue({ periods: [first, last], models: [], sources: [] });
    const drill = vi.fn();
    render(<RecordChart filter={{}} schedule={createSectionQueue()} locale="en" trail={[]} view={{metric:"tokens",split:"model"}}
      onViewChange={() => {}} onDrill={drill} onUndo={() => {}} />);
    const earlier = await screen.findByRole("button", {name: /2026-11-01 12:00/});
    earlier.focus();
    await userEvent.tab();
    expect(screen.getByRole("button", {name: /2026-11-02 12:00/})).toHaveFocus();
    await userEvent.keyboard("{Enter}");
    expect(drill).toHaveBeenCalledWith(expect.objectContaining({filter:{since:last.since,until:last.until,start_at:last.start_at,end_at:end}}));
  }
);
