import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { COPY } from "../../app/i18n";
import { DEFAULT_EXPLORER_QUERY } from "../../app/secondary";
import { emptyExplorer } from "../../test/fixtures";
import { ExplorerPanel } from "./ExplorerPanel";

describe("ExplorerPanel", () => {
  it("shows the returned ranking beside a partial-coverage reason", () => {
    const query = { ...DEFAULT_EXPLORER_QUERY, group_by: "model", metric: "turns" };
    render(<ExplorerPanel query={query} status="ready" copy={COPY.en} onChange={vi.fn()}
      payload={emptyExplorer({
        ...query,
        support: { supported: true, level: "degraded", reason: "Missing turn facts for codex." },
        rows: [{ key: "model-a", label: "Model A", value: 24, share: 1, is_other: false }],
      })} />);
    expect(screen.getByRole("columnheader", { name: "Model" })).toBeInTheDocument();
    expect(screen.getByRole("columnheader", { name: "Turns" })).toBeInTheDocument();
    expect(screen.getByText("Model A")).toBeInTheDocument();
    expect(screen.getByTestId("explorer-reason")).toHaveTextContent("Missing turn facts");
  });

  it("lets the user correct an unsupported query with the keyboard", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(
      <ExplorerPanel
        query={DEFAULT_EXPLORER_QUERY}
        status="ready"
        payload={emptyExplorer({
          support: {
            supported: false,
            level: "unsupported",
            reason: "token_type filters only support the Token usage metric.",
            strategy: "none",
          },
          warning: "token_type filters only support the Token usage metric.",
        })}
        copy={COPY.en}
        onChange={onChange}
      />,
    );
    expect(screen.getByTestId("explorer-reason")).toHaveTextContent(
      "token_type filters only support the Token usage metric.",
    );
    await user.tab();
    expect(screen.getByTestId("explorer-metric")).toHaveFocus();
    await user.selectOptions(screen.getByTestId("explorer-metric"), "total_tokens");
    expect(onChange).toHaveBeenCalledWith({ ...DEFAULT_EXPLORER_QUERY, metric: "total_tokens" });
  });
});
