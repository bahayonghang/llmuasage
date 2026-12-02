import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { invoke } from "@tauri-apps/api/core";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { Shell } from "../app/shell";
import { emptyInteractiveSnapshot, handleDesktopOpsCommand, runtimeInfo } from "../test/fixtures";

// The frontend tsconfig targets the browser. Use Vitest's Node host for its fixture files.
const { readFileSync } = await vi.importActual<{
  readFileSync(path: string, encoding: "utf8"): string;
}>("node:fs");

const invokeMock = vi.mocked(invoke);

function roleValues(view: Window, button: HTMLElement) {
  const root = view.getComputedStyle(button.ownerDocument.documentElement);
  function resolve(value: string): string {
    const variable = /^var\((--[\w-]+)\)$/.exec(value.trim());
    return variable ? resolve(root.getPropertyValue(variable[1])) : value.trim().toLowerCase();
  }
  const style = view.getComputedStyle(button);
  return [
    ...["--ink", "--muted", "--input", "--output"].map((role) => resolve(root.getPropertyValue(role))),
    resolve(style.backgroundColor),
    resolve(style.color),
  ];
}

describe("Sky theme", () => {
  beforeEach(() => {
    invokeMock.mockImplementation(async (command: string, args?: unknown) => {
      const ops = handleDesktopOpsCommand(command, args);
      if (ops !== undefined) {
        return ops;
      }
      if (command === "runtime_info") {
        return runtimeInfo();
      }
      if (command === "dashboard_interactive") {
        return emptyInteractiveSnapshot();
      }
      if (command === "cancel_queries") {
        return null;
      }
      return null;
    });
  });

  it("shows the same text, token series and filled action colors on both clients", async () => {
    const frame = document.createElement("iframe");
    document.body.append(frame);
    try {
      const web = frame.contentWindow!;
      const source = readFileSync("../src/web/shell.rs", "utf8");
      const shell = new DOMParser().parseFromString(source.slice(source.indexOf("<!DOCTYPE html>")), "text/html");
      const sheet = web.document.createElement("style");
      sheet.textContent = Array.from(shell.querySelectorAll<HTMLLinkElement>('link[rel="stylesheet"]'),
        (link) => readFileSync("../src/web/" + link.getAttribute("href"), "utf8"),
      ).join("\n");
      web.document.head.append(sheet);
      const apply = web.document.importNode(shell.querySelector<HTMLButtonElement>("#filters-apply")!, true);
      const cancel = web.document.importNode(shell.querySelector<HTMLButtonElement>("#btn-sync")!, true);
      cancel.disabled = false;
      cancel.dataset.jobStatus = "running";
      const logs = web.document.createElement("table");
      logs.className = "data-table logs-table";
      logs.innerHTML = "<thead><tr><th>Time</th></tr></thead><tbody><tr><td>2026-04-01</td></tr></tbody>";
      web.document.body.append(apply, cancel, logs);

      render(<Shell />);
      const sync = await screen.findByTestId<HTMLButtonElement>("sync-button");
      const toggle = screen.getByTestId("theme-toggle");
      const user = userEvent.setup();
      for (const [theme, expected] of [
        ["dark", ["#e7edf3", "#a3afbd", "#82c0ff", "#7cd18f", "#82c0ff", "#1c2530"]],
        ["light", ["#24303a", "#5c6b76", "#1f6cb0", "#317a45", "#1f6cb0", "#ffffff"]],
      ] as const) {
        web.document.documentElement.dataset.theme = theme;
        await waitFor(() => expect(document.documentElement.dataset.theme).toBe(theme));
        expect(roleValues(web, apply)).toEqual(expected);
        expect(roleValues(window, sync)).toEqual(expected);
        const cell = logs.querySelector("td")!;
        expect(roleValues(web, cell).at(-1)).toBe(expected[0]);
        expect(roleValues(web, logs.querySelector("th")!).at(-1)).toBe(expected[1]);
        expect(web.getComputedStyle(logs.querySelector("th")!).fontSize).toBe("12px");
        const warningPair = theme === "dark" ? ["#f1c477", "#1c2530"] : ["#784c08", "#fafcfe"];
        expect(roleValues(web, cancel).slice(-2)).toEqual(warningPair);
        if (theme === "dark") {
          toggle.focus();
          await user.keyboard("{Enter}");
        }
      }
    } finally {
      frame.remove();
    }
  });
});
