import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { invoke } from "@tauri-apps/api/core";
import { describe, expect, it, vi } from "vitest";
import { COPY } from "../../app/i18n";
import { emptyQuota } from "../../test/fixtures";
import { QuotaPage } from "./QuotaPage";

const invokeMock = vi.mocked(invoke);

const outputReport = {
  outputs: [
    {
      provider: "Codex",
      plan: "plus",
      email: " user@example.com ",
      metrics: [
        { label: "Session", used_percent: 40, remaining_percent: 60, resets_at: "2026-12-01T18:00:00Z" },
        { label: "Weekly", used_percent: 59, remaining_percent: 41, remaining_label: "41 credits", resets_at: "2026-12-02T08:00:00+02:00" },
        { label: "Extra", used_percent: 100, remaining_percent: 0, remaining_label: "0 credits", resets_at: null },
        { label: "Monthly", used_percent: 10, remaining_percent: 90, resets_at: "2026-12-03T15:00:00" },
      ],
    },
  ],
  diagnostics: [{ provider: "Claude", message: "HTTP 429", severity: "error" }],
};

describe("QuotaPage", () => {
  it("associates every quota window with its own remaining units and UTC reset", async () => {
    invokeMock.mockResolvedValue(emptyQuota({ report: outputReport }));
    render(<QuotaPage copy={COPY.en} />);
    const table = await screen.findByRole("table", { name: "Codex" });
    expect(within(table).getByRole("row", { name: "Window Remaining Resets at" })).toBeVisible();
    for (const [name, remaining, reset] of [
      ["Session", "60%", "2026-12-01 18:00:00 UTC"],
      ["Weekly", "41 credits", "2026-12-02 06:00:00 UTC"],
      ["Extra", "0 credits", "—"],
      ["Monthly", "90%", "2026-12-03T15:00:00 (time zone unspecified)"],
    ]) {
      const row = within(table).getByRole("row", { name: new RegExp(name) });
      expect(within(row).getByRole("rowheader", { name })).toBeVisible();
      expect(within(row).getByRole("cell", { name: remaining })).toBeVisible();
      expect(within(row).getByRole("cell", { name: reset })).toBeVisible();
    }
  });

  it("keeps a plan-only provider separate from providers with quota windows", async () => {
    invokeMock.mockResolvedValue(emptyQuota({ report: {
      ...outputReport,
      outputs: [...outputReport.outputs, { provider: "Grok", plan: "Synthetic plan", metrics: [] }],
    } }));
    render(<QuotaPage copy={COPY.en} />);
    const provider = await screen.findByTestId("quota-output-grok");
    expect(within(provider).getByText("No quota windows reported.")).toBeVisible();
    expect(provider).toHaveTextContent("Synthetic plan");
    expect(screen.getByRole("table", { name: "Codex" })).toBeVisible();
    expect(screen.queryByText(COPY.en.quotaEmpty)).not.toBeInTheDocument();
  });

  it("shows empty state when there are no credentials/outputs", async () => {
    invokeMock.mockResolvedValue(emptyQuota());
    render(<QuotaPage copy={COPY.zh} />);
    await waitFor(() => expect(screen.getByTestId("quota-empty")).toBeInTheDocument());
    expect(screen.queryByTestId("quota-outputs")).not.toBeInTheDocument();
    expect(invokeMock).toHaveBeenCalledWith("fetch_quota", { bypassCache: false });
  });

  it("shows provider failures without claiming local credentials are missing", async () => {
    invokeMock.mockResolvedValue(emptyQuota({ report: { outputs: [], diagnostics: outputReport.diagnostics } }));
    render(<QuotaPage copy={COPY.en} />);
    expect(await screen.findByTestId("quota-diagnostics")).toHaveTextContent("Claude: HTTP 429");
    expect(screen.queryByText(COPY.en.quotaEmpty)).not.toBeInTheDocument();
    expect(screen.queryByTestId("quota-outputs")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Refresh" })).toBeEnabled();
  });

  it("keeps the last result during a refresh and restores the control after an IPC error", async () => {
    const user = userEvent.setup();
    let rejectRefresh!: (reason: Error) => void;
    const pending = new Promise((_, reject) => { rejectRefresh = reject; });
    invokeMock.mockResolvedValueOnce(emptyQuota({ cache_hit: true, report: outputReport })).mockReturnValueOnce(pending);
    render(<QuotaPage copy={COPY.en} />);
    const table = await screen.findByRole("table", { name: "Codex" });
    const refresh = screen.getByRole("button", { name: "Refresh" });
    await user.click(refresh);
    expect(refresh).toBeDisabled();
    expect(screen.getByRole("status")).toHaveTextContent(COPY.en.quotaLoading);
    expect(table).toHaveTextContent("41 credits");
    rejectRefresh(new Error("Desktop connection lost"));
    expect(await screen.findByRole("alert")).toHaveTextContent("Desktop connection lost");
    expect(refresh).toBeEnabled();
    expect(table).toHaveTextContent("41 credits");
    expect(screen.getByText(COPY.en.quotaCached)).toBeVisible();
  });

  it("shows and hides the trimmed account with the keyboard", async () => {
    const user = userEvent.setup();
    invokeMock.mockResolvedValue(emptyQuota({ report: outputReport }));
    render(<QuotaPage copy={COPY.zh} />);
    expect(await screen.findByText(COPY.zh.quotaEmailHidden)).toBeVisible();
    expect(screen.queryByText("user@example.com")).not.toBeInTheDocument();
    await user.tab();
    expect(screen.getByRole("button", { name: COPY.zh.quotaShowEmail })).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(screen.getByText("user@example.com")).toBeVisible();
    await user.keyboard(" ");
    expect(screen.queryByText("user@example.com")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: COPY.zh.quotaShowEmail })).toHaveFocus();
  });

  it("shows outputs, hidden email, diagnostics, cache_hit, then refresh bypasses cache", async () => {
    const user = userEvent.setup();
    invokeMock.mockImplementation(async (command: string, args?: unknown) => {
      if (command !== "fetch_quota") {
        throw new Error(`unexpected ${command}`);
      }
      const bypass = Boolean((args as { bypassCache?: boolean } | undefined)?.bypassCache);
      return {
        cache_hit: !bypass,
        report: outputReport,
      };
    });
    render(<QuotaPage copy={COPY.en} />);
    await waitFor(() => expect(screen.getByTestId("quota-output-codex")).toBeInTheDocument());
    expect(screen.getByTestId("quota-cache-hit")).toHaveAttribute("data-cache-hit", "true");
    expect(screen.getByTestId("quota-email-codex")).toHaveTextContent(COPY.en.quotaEmailHidden);
    expect(screen.getByTestId("quota-diagnostics")).toHaveTextContent("HTTP 429");
    expect(screen.getByTestId("quota-outputs")).toHaveTextContent("plus");
    await user.click(screen.getByTestId("quota-refresh"));
    await waitFor(() => expect(screen.getByTestId("quota-cache-hit")).toHaveAttribute("data-cache-hit", "false"));
    expect(invokeMock).toHaveBeenCalledWith("fetch_quota", { bypassCache: true });
  });
});
