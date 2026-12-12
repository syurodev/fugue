import { describe, expect, it } from "vitest";
import type { AccountVM } from "./accountsModel";
import type { TaskNodeVM, TeamViewVM, UsageVM } from "./teamTypes";
import {
  type BudgetMeter,
  budgetMeters,
  budgetWarning,
  formatBudgetSeconds,
  limitLevel,
  meterText,
  nodeUsageText,
  quotaLevel,
  quotaLevels,
  quotaMeters,
  quotaWarning,
  teamElapsedMs,
} from "./teamUsageModel";

const task = (taskId: string, extra: Partial<TaskNodeVM> = {}): TaskNodeVM => ({
  taskId,
  parentTaskId: "",
  retryOf: "",
  followUpOf: "",
  followUpMode: "",
  followUpReason: "",
  attempt: 1,
  hierarchyRole: "member",
  catalogRole: taskId,
  vendor: "claude",
  model: "opus",
  effort: "",
  permission: "",
  accountId: "",
  state: "running",
  failureCode: "",
  sessionId: "",
  goal: "",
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
  ...extra,
});

const account = (extra: Partial<AccountVM> = {}): AccountVM => ({
  vendor: "claude",
  state: "ok",
  pausedUntil: "",
  login: "logged_in",
  quotaKnown: true,
  quotaGate: 0.85,
  windows: [],
  updatedAt: "",
  cli: "installed",
  checkedAt: "",
  checkFailed: false,
  checkOutcome: "ok",
  extraAccountsIgnored: "",
  ...extra,
});

const window = (utilization: number, status = "allowed") => ({ name: "5h", group: "", label: "", utilization, resetsAt: "", status });

const team = (tasks: readonly TaskNodeVM[], budget: TeamViewVM["budget"], state = "active"): Pick<TeamViewVM, "budget" | "tasks" | "summary"> => ({
  budget,
  tasks,
  summary: {
    teamId: "t",
    workspaceId: "w",
    sessionId: "s",
    state,
    waitingReason: "",
    taskCount: tasks.length,
    runningCount: 0,
    askingCount: 0,
    failedCount: 0,
    lastSeq: 1,
    updatedAtMs: 0,
  },
});

const usage = (inputTokens: number, outputTokens: number, cachedTokens: number, costMinor: number, currency = "USD"): UsageVM => ({
  inputTokens,
  outputTokens,
  cachedTokens,
  costMinor,
  currency,
});

describe("limitLevel", () => {
  it("is near from 80% of the limit and over at it", () => {
    expect(limitLevel(7, 10)).toBe("ok");
    expect(limitLevel(8, 10)).toBe("near");
    expect(limitLevel(9, 10)).toBe("near");
    expect(limitLevel(10, 10)).toBe("over");
    expect(limitLevel(12, 10)).toBe("over");
  });

  it("never warns for a limit that is not set or a figure that is not a number", () => {
    expect(limitLevel(5, 0)).toBe("ok");
    expect(limitLevel(5, -1)).toBe("ok");
    expect(limitLevel(Number.NaN, 10)).toBe("ok");
  });
});

describe("budgetMeters", () => {
  const lead = task("lead", { hierarchyRole: "lead", startedAtMs: 1_000_000, elapsedMs: 60_000 });

  it("has no meters without a budget", () => {
    expect(budgetMeters(team([lead, task("a")], null), 0)).toEqual([]);
  });

  it("counts every task but the lead, retries included, against max_agents", () => {
    const tasks = [lead, task("a"), task("b"), task("a~r2", { retryOf: "a", attempt: 2 }), task("c")];
    const [agents] = budgetMeters(team(tasks, { maxAgents: 5, maxDurationSeconds: 0 }), 0);
    expect(agents).toEqual({ kind: "agents", used: 4, limit: 5, level: "near" });
    const [full] = budgetMeters(team([...tasks, task("d")], { maxAgents: 5, maxDurationSeconds: 0 }), 0);
    expect(full?.level).toBe("over");
  });

  it("measures time from the first start to now while the team is active", () => {
    const tasks = [lead, task("a", { startedAtMs: 1_030_000 })];
    const view = team(tasks, { maxAgents: 0, maxDurationSeconds: 100 });
    expect(budgetMeters(view, 1_000_000 + 79_000)).toEqual([{ kind: "time", used: 79, limit: 100, level: "ok" }]);
    expect(budgetMeters(view, 1_000_000 + 80_000)[0]?.level).toBe("near");
    expect(budgetMeters(view, 1_000_000 + 100_000)[0]?.level).toBe("over");
  });

  it("stops the clock at the last end once the team is not active", () => {
    const done = [task("lead", { hierarchyRole: "lead", startedAtMs: 1_000_000, endedAtMs: 1_050_000 })];
    expect(teamElapsedMs(done, "done", 9_000_000)).toBe(50_000);
    expect(teamElapsedMs(done, "active", 9_000_000)).toBe(8_000_000);
    expect(teamElapsedMs([task("q")], "active", 9_000_000)).toBe(0);
  });
});

describe("meter and warning text", () => {
  const near: BudgetMeter = { kind: "agents", used: 5, limit: 6, level: "near" };
  const over: BudgetMeter = { kind: "time", used: 7300, limit: 7200, level: "over" };

  it("formats the figures", () => {
    expect(meterText(near)).toBe("5 / 6 agents");
    expect(meterText(over)).toBe("2h01m / 2h");
    expect(formatBudgetSeconds(45)).toBe("45s");
    expect(formatBudgetSeconds(720)).toBe("12m");
    expect(formatBudgetSeconds(5400)).toBe("1h30m");
  });

  it("warns only when a limit is near or used up", () => {
    expect(budgetWarning(near)).toBe("Agent budget nearly used: 5 / 6 agents");
    expect(budgetWarning(over)).toBe("Time budget used up: 2h01m / 2h");
    expect(budgetWarning({ ...near, level: "ok" })).toBeNull();
  });
});

describe("quota", () => {
  it("is over at the account's gate, or when a window is rejected, and near before the gate", () => {
    expect(quotaLevel(account({ windows: [window(0.5)] })).level).toBe("ok");
    expect(quotaLevel(account({ windows: [window(0.7), window(0.2)] })).level).toBe("near");
    expect(quotaLevel(account({ windows: [window(0.85)] })).level).toBe("over");
    expect(quotaLevel(account({ windows: [window(0.4, "rejected")] })).level).toBe("over");
  });

  it("uses the worst window, clamped, and 1 as the limit when no gate applies", () => {
    expect(quotaLevel(account({ quotaGate: 0, windows: [window(0.9), window(1.4)] }))).toEqual({ fraction: 1, level: "over" });
    expect(quotaLevel(account({ quotaGate: 0, windows: [window(0.85)] })).level).toBe("near");
  });

  it("says nothing for a vendor that reports no quota", () => {
    expect(quotaLevel(account({ quotaKnown: false, windows: [window(0.99)] }))).toEqual({ fraction: 0, level: "ok" });
  });

  it("has one meter per vendor the team runs on, and none for an account that is not known", () => {
    const tasks = [task("a"), task("b"), task("c", { vendor: "codex" }), task("d", { vendor: "agy" })];
    const accounts = [
      account({ windows: [window(0.9)] }),
      account({ vendor: "codex", windows: [window(0.1)] }),
      account({ vendor: "other", windows: [window(0.9)] }),
    ];
    const meters = quotaMeters(tasks, accounts);
    expect(meters.map((m) => [m.vendor, m.level])).toEqual([
      ["claude", "over"],
      ["codex", "ok"],
    ]);
    expect(quotaLevels(meters).get("claude")).toBe("over");
    expect(quotaLevels(meters).get("agy")).toBeUndefined();
  });

  it("phrases the warning with the vendor and the percentage", () => {
    expect(quotaWarning({ vendor: "claude", fraction: 0.912, level: "near" })).toBe("claude quota nearly used: 91%");
    expect(quotaWarning({ vendor: "claude", fraction: 1, level: "over" })).toBe("claude quota at its limit: 100%");
    expect(quotaWarning({ vendor: "claude", fraction: 0.2, level: "ok" })).toBeNull();
  });
});

describe("nodeUsageText", () => {
  it("shows tokens and the price the vendor reported", () => {
    expect(nodeUsageText(usage(52_300, 7_900, 18_400, 27))).toEqual({
      tokens: "60.2K tokens",
      cost: "$0.27",
      detail: "Input 52.3K · output 7.9K · cached 18.4K",
    });
  });

  it("shows no price for a subscription account, and nothing before a task reports usage", () => {
    expect(nodeUsageText(usage(900, 100, 0, 0, ""))?.cost).toBe("");
    expect(nodeUsageText(null)).toBeNull();
    expect(nodeUsageText(usage(0, 0, 0, 0, ""))).toBeNull();
  });
});
