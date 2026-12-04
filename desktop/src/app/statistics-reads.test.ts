import { beforeEach, expect, it, vi } from "vitest";
import { StatisticsReads } from "./statistics-reads";
import { invokeCommand } from "../runtime/invoke";

vi.mock("../runtime/invoke", () => ({ invokeCommand: vi.fn() }));
const invoke = vi.mocked(invokeCommand);
const args = {request:{request_id:1,filter:{}}};
let reads: StatisticsReads;

function pendingRevision() {
  let resolve!: (revision: string) => void;
  reads.begin(new Promise<string>(done => { resolve = done; }));
  return resolve;
}

beforeEach(async () => {
  invoke.mockReset().mockResolvedValue(undefined);
  reads = new StatisticsReads();
  reads.begin(Promise.resolve("one"));
  await Promise.resolve();
});

it("dispatches a known miss while revision validation is pending", async () => {
  const validate = pendingRevision();
  invoke.mockResolvedValue("fresh");
  const result = reads.read("logs", args);
  expect(invoke).toHaveBeenCalledTimes(1);
  validate("one");
  await expect(result).resolves.toBe("fresh");
});

it("validates a cache hit before returning it", async () => {
  invoke.mockResolvedValueOnce("old").mockResolvedValueOnce("new");
  await reads.read("logs", args);
  const validate = pendingRevision();
  const result = reads.read("logs", args);
  expect(invoke).toHaveBeenCalledTimes(1);
  validate("two");
  await expect(result).resolves.toBe("new");
});

it("rereads a speculative miss when the revision changes", async () => {
  const validate = pendingRevision();
  invoke.mockResolvedValueOnce("old").mockResolvedValueOnce("new");
  const result = reads.read("logs", args);
  validate("two");
  await expect(result).resolves.toBe("new");
  await expect(reads.read("logs", args)).resolves.toBe("new");
  expect(invoke).toHaveBeenCalledTimes(2);
});

it("discards a result when a later navigation supersedes its validation", async () => {
  const validate = pendingRevision();
  const result = reads.read("logs", args);
  reads.begin(Promise.resolve("two"));
  validate("one");
  await expect(result).rejects.toThrow("cancelled");
});

it("reads a previously invalidated section once after consecutive external writes", async () => {
  invoke.mockResolvedValueOnce("first").mockResolvedValueOnce("updated");
  await reads.read("statistics_summary", args);
  reads.begin(Promise.resolve("two"));
  await Promise.resolve();
  const validate = pendingRevision();
  const result = reads.read("statistics_summary", args);
  expect(invoke).toHaveBeenCalledTimes(1);
  validate("three");
  await expect(result).resolves.toBe("updated");
  expect(invoke).toHaveBeenCalledTimes(2);
});
