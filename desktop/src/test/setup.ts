import "@testing-library/jest-dom/vitest";
import { cleanup } from "@testing-library/react";
import { afterEach, vi } from "vitest";
import { resetRequestIdCounter } from "../runtime/invoke";
import "../styles/tokens.css";
import "../styles/layout.css";

vi.mock("@tauri-apps/api/core", () => ({
  invoke: vi.fn(),
}));

vi.mock("@tauri-apps/plugin-dialog", () => ({
  save: vi.fn(),
}));

vi.mock("@tauri-apps/plugin-fs", () => ({
  writeTextFile: vi.fn(),
}));

afterEach(() => {
  cleanup();
  resetRequestIdCounter();
  vi.useRealTimers();
  vi.clearAllMocks();
  document.documentElement.removeAttribute("data-theme");
});
