import { describe, expect, it } from "vitest";
import { formatCost, formatOffset, formatTokens, traceModel, usageRows } from "./teamMetrics";
import type { TaskNodeVM } from "./teamTypes";

const task = (id: string, parent: string, over: Partial<TaskNodeVM> = {}): TaskNodeVM => ({
  taskId: id,
  parentTaskId: parent,
  retryOf: "",
  followUpOf: "",
  followUpMode: "",
  followUpReason: "",
  attempt: 1,
  hierarchyRole: parent === "" ? "lead" : "member",
  catalogRole: id,
  vendor: "claude",
  model: "m",
  accountId: "",
  state: "running",
  failureCode: "",
  sessionId: "",
  goal: id,
  writeScope: [],
  dependsOn: [],
  lastChannelSeq: 0,
  elapsedMs: 0,
  name: "",
  usage: null,
  tools: [],
  startedAtMs: 0,
  endedAtMs: 0,
  toolSpans: [],
  toolCallCount: 0,
  workItem: null,
  repo: "",
  effort: "",
  permission: "",
  ...over,
});
const usage = (costMinor: number, currency = "USD") => ({ inputTokens: 1000, outputTokens: 100, cachedTokens: 0, costMinor, currency });

describe("team metrics formats (DA-E13)", () => {
  it("shortens token counts and offsets", () => {
    expect([formatTokens(999), formatTokens(39500), formatTokens(1_200_000), formatTokens(2000)]).toEqual(["999", "39.5K", "1.2M", "2K"]);
    expect([formatOffset(0), formatOffset(45_000), formatOffset(75_000), formatOffset(120_000)]).toEqual(["0s", "45s", "1m15s", "2m"]);
  });

  it("draws integer minor units in the currency and a dash for a subscription account", () => {
    expect(formatCost(219, "USD")).toBe("$2.19");
    expect(formatCost(500, "JPY")).toBe("¥500");
    expect(formatCost(0, "")).toBe("—");
  });
});

describe("usage rows", () => {
  const tasks = [
    task("lead", "", { usage: usage(64) }),
    task("a", "lead", { usage: usage(27) }),
    task("a1", "a", { usage: usage(2) }),
    task("b", "lead", { usage: usage(0, "") }),
  ];

  it("sums a branch under its parent and scales the bar to the largest cost", () => {
    const rows = new Map(usageRows(tasks).map((r) => [r.node.taskId, r]));
    expect(rows.get("lead")?.branchMinor).toBe(93);
    expect(rows.get("a")?.branchMinor).toBe(29);
    expect(rows.get("a1")?.branchMinor).toBeNull();
    expect(rows.get("lead")?.share).toBe(1);
    expect(rows.get("a")?.share).toBeCloseTo(27 / 64);
    expect(rows.get("b")?.share).toBe(0);
  });
});

describe("trace model", () => {
  const tasks = [
    task("lead", "", { startedAtMs: 1_000, endedAtMs: 101_000 }),
    task("a", "lead", {
      startedAtMs: 11_000,
      endedAtMs: 51_000,
      toolCallCount: 3,
      toolSpans: [{ name: "Read", kind: "builtin", startedAtMs: 21_000, durationMs: 10_000, status: "succeeded" }],
    }),
    task("b", "lead", { startedAtMs: 61_000 }),
    task("c", "lead"),
  ];

  it("places each bar across the window from the first start to the last end", () => {
    const m = traceModel(tasks, 90_000);
    const row = new Map(m.rows.map((r) => [r.node.taskId, r]));
    expect(m.startMs).toBe(1_000);
    expect(m.endMs).toBe(101_000);
    expect(row.get("lead")?.left).toBe(0);
    expect(row.get("lead")?.width).toBe(1);
    expect(row.get("a")?.left).toBeCloseTo(0.1);
    expect(row.get("a")?.width).toBeCloseTo(0.4);
    expect(row.get("a")?.spans[0]?.left).toBeCloseTo(0.2);
    expect(row.get("a")?.spans[0]?.width).toBeCloseTo(0.1);
    expect(row.get("a")?.unlisted).toBe(2);
  });

  it("runs an unfinished task to now and gives a task that never started no bar", () => {
    const row = new Map(traceModel(tasks, 90_000).rows.map((r) => [r.node.taskId, r]));
    expect(row.get("b")?.running).toBe(true);
    expect((row.get("b")?.left ?? 0) + (row.get("b")?.width ?? 0)).toBeCloseTo(0.89);
    expect(row.get("c")?.width).toBe(0);
  });

  it("gives an empty window when nothing started", () => {
    expect(traceModel([task("lead", "")], 5).endMs).toBe(0);
  });
});
