import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";
import { COPY } from "../../app/i18n";
import { HeatmapPanel } from "./HeatmapPanel";
import { HourOfWeekPanel } from "./HourOfWeekPanel";

it("exposes the date, zero tokens and measured requests when a calendar date receives keyboard focus", async () => {
  const user = userEvent.setup();
  render(<HeatmapPanel status="ready" copy={COPY.en} onDateClick={() => {}}
    rows={[{ date: "2026-04-03", event_count: 24, total_tokens: 0 }]} />);
  await user.tab();
  expect(screen.getByRole("button", { name: /2026-04-03.*0 tokens.*24 requests/i })).toHaveFocus();
  expect(screen.getByText(/2026-04-03.*0 tokens.*24 requests/i)).toBeVisible();
});

it.each([false, true])("restores keyboard focus after a loading cycle unless another control took focus (%s)", async (moveFocus) => {
  const user = userEvent.setup();
  const date = "2026-04-02";
  const rows = [{ date, event_count: 8, total_tokens: 176 }];
  const view = (loading: boolean) => <>
    <HeatmapPanel status={loading ? "loading" : "ready"} rows={loading ? null : rows}
      copy={COPY.en} onDateClick={() => {}} />
    <button>Next control</button>
  </>;
  const { rerender } = render(view(false));
  await user.tab();
  await user.keyboard("{Enter}");
  rerender(view(true));
  const next = screen.getByRole("button", { name: "Next control" });
  if (moveFocus) next.focus();
  rerender(view(false));
  expect(moveFocus ? next : screen.getByTestId(`heatmap-date-${date}`)).toHaveFocus();
});

it("lists measured hourly zeros separately from an empty or degraded result", async () => {
  const user = userEvent.setup();
  const props = { status: "ready" as const, copy: COPY.en };
  const { rerender } = render(<HourOfWeekPanel {...props}
    cells={[{ dow: 4, hour: 3, event_count: 2, total_tokens: 0 }]} />);
  await user.click(screen.getByText(COPY.en.exactHours));
  expect(screen.getByRole("row", { name: /Fri 03:00 0 2/i })).toBeVisible();
  rerender(<HourOfWeekPanel {...props} cells={[]} />);
  expect(screen.getByText(COPY.en.emptyRows)).toBeVisible();
  rerender(<HourOfWeekPanel {...props} status="degraded" reason="source offline" cells={null} />);
  expect(screen.getByText("source offline")).toBeVisible();
});
