import { describe, expect, it } from "vitest";
import { ancestorsOf, buildTree, flattenTree, formatElapsed, memberRows, reuseView, revisionKey, stateBadge, summarizeTree } from "./teamTreeModel";
import type { ChannelLineVM, TaskNodeVM, TeamViewVM } from "./teamTypes";

const node = (taskId: string, extra: Partial<TaskNodeVM> = {}): TaskNodeVM => ({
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
  effort: "",
  permission: "",
  ...extra,
});

const view = (tasks: readonly TaskNodeVM[]): TeamViewVM => ({
  summary: {
    teamId: "t1",
    workspaceId: "w",
    sessionId: "s",
    state: "active",
    waitingReason: "",
    taskCount: tasks.length,
    runningCount: 0,
    askingCount: 0,
    failedCount: 0,
    lastSeq: 1,
    updatedAtMs: 0,
  },
  vaultLocked: false,
  title: "T",
  brief: "",
  budget: null,
  pendingRequestId: "",
  tasks,
  diffText: "",
  diffTruncated: false,
  totalUsage: null,
  workItems: [],
  base: "",
  contextFiles: [],
  baseBranches: [],
  leadBranch: "",
  leadApprovalMode: "",
  leadPermissionMode: "",
  repoRequired: false,
  repos: [],
});

const TASKS = [
  node("lead", { hierarchyRole: "lead" }),
  node("mgr", { parentTaskId: "lead", hierarchyRole: "team_manager" }),
  node("a", { parentTaskId: "mgr", state: "failed" }),
  node("b", { parentTaskId: "mgr", state: "asking" }),
  node("a~r2", { parentTaskId: "mgr", retryOf: "a", attempt: 2 }),
];

describe("stateBadge", () => {
  it("colours each state as the spec says and dims queued and stopped", () => {
    expect(stateBadge("running").tone).toBe("info");
    expect(stateBadge("done").tone).toBe("success");
    expect(stateBadge("asking")).toEqual({ label: "needs you", tone: "warning", dim: false });
    expect(stateBadge("failed").tone).toBe("danger");
    expect(stateBadge("unknown").tone).toBe("violet");
    expect(stateBadge("stopped")).toEqual({ label: "stopped", tone: "neutral", dim: true });
    expect(stateBadge("queued").dim).toBe(true);
    expect(stateBadge("").label).toBe("unknown");
  });
});

describe("agent tree", () => {
  it("nests children under their parent and puts a retry right under the attempt it replaces", () => {
    const rows = flattenTree(buildTree(TASKS), new Set());
    expect(rows.map((r) => [r.node.taskId, r.depth])).toEqual([
      ["lead", 0],
      ["mgr", 1],
      ["a", 2],
      ["a~r2", 2],
      ["b", 2],
    ]);
  });

  it("hides a collapsed subtree and reports its size; a leaf never shows as collapsed", () => {
    const rows = flattenTree(buildTree(TASKS), new Set(["mgr", "b"]));
    expect(rows.map((r) => r.node.taskId)).toEqual(["lead", "mgr"]);
    expect(rows[1]).toMatchObject({ childCount: 3, collapsed: true });
    const leaf = flattenTree(buildTree(TASKS), new Set(["b"])).find((r) => r.node.taskId === "b");
    expect(leaf?.collapsed).toBe(false);
  });

  it("survives a parent that is missing or a cycle", () => {
    const odd = [
      node("x", { parentTaskId: "gone" }),
      node("p", { parentTaskId: "q" }),
      node("q", { parentTaskId: "p" }),
      node("self", { parentTaskId: "self" }),
    ];
    const rows = flattenTree(buildTree(odd), new Set());
    expect(rows.map((r) => r.node.taskId).sort()).toEqual(["p", "q", "self", "x"]);
  });

  it("lists the ancestors a jump has to open", () => {
    expect(ancestorsOf(TASKS, "a")).toEqual(["mgr", "lead"]);
    expect(ancestorsOf(TASKS, "lead")).toEqual([]);
    expect(ancestorsOf(TASKS, "nope")).toEqual([]);
  });

  it("summarises agents, running, needs-you and failed for the top bar", () => {
    const s = summarizeTree(TASKS);
    expect(s.agentCount).toBe(4);
    expect(s.runningCount).toBe(2); // mgr and a~r2
    expect(s.needsYou.map((n) => n.taskId)).toEqual(["b"]);
    expect(s.failed.map((n) => n.taskId)).toEqual(["a"]);
  });

  it("formats the run time", () => {
    expect(formatElapsed(0)).toBe("—");
    expect(formatElapsed(450)).toBe("1s");
    expect(formatElapsed(65_000)).toBe("1m05s");
    expect(formatElapsed(3_725_000)).toBe("1h02m");
  });
});

describe("revision reuse (DA-E07: 12 agents, unchanged cards stay)", () => {
  const twelve = Array.from({ length: 12 }, (_, i) => node(`n${i}`, { parentTaskId: i === 0 ? "" : "n0", hierarchyRole: i === 0 ? "lead" : "member" }));

  it("keeps the object of every task whose revision did not change and replaces only the one that did", () => {
    const prev = view(twelve);
    const nextTasks = twelve.map((t, i) => (i === 5 ? { ...t, state: "done", lastChannelSeq: 9 } : { ...t }));
    const next = reuseView(prev, view(nextTasks));
    expect(next.tasks.filter((t, i) => t === prev.tasks[i])).toHaveLength(11);
    expect(next.tasks[5]).not.toBe(prev.tasks[5]);
    expect(next.tasks[5]?.state).toBe("done");
  });

  it("returns the same task list when no revision changed, even if the team summary did", () => {
    const prev = view(twelve);
    const next = reuseView(prev, { ...view(twelve.map((t) => ({ ...t }))), title: "renamed" });
    expect(next.tasks).toBe(prev.tasks);
    expect(next.title).toBe("renamed");
  });

  it("has a revision that changes with what a card draws and not otherwise", () => {
    const base = node("x");
    expect(revisionKey(base)).toBe(revisionKey({ ...base }));
    for (const change of [{ state: "done" }, { model: "sonnet" }, { elapsedMs: 5 }, { lastChannelSeq: 3 }, { goal: "g" }, { attempt: 2 }]) {
      expect(revisionKey({ ...base, ...change })).not.toBe(revisionKey(base));
    }
    expect(reuseView(undefined, view(twelve)).tasks).toHaveLength(12);
  });

  it("keeps no stale node: a refetch that changes any field of a task yields a new node object", () => {
    // Typed as the whole node, so a field added to TaskNodeVM fails to compile here until the sample (and so this test) covers it.
    const sample: TaskNodeVM = {
      ...node("x"),
      followUpOf: "f",
      followUpMode: "resumed",
      followUpReason: "r",
      effort: "high",
      permission: "read",
      accountId: "default",
      failureCode: "code",
      sessionId: "s",
      goal: "g",
      writeScope: ["a"],
      dependsOn: ["d"],
      lastChannelSeq: 1,
      elapsedMs: 2,
      name: "n",
      usage: { inputTokens: 1, outputTokens: 2, cachedTokens: 3, costMinor: 4, currency: "USD" },
      tools: [{ name: "Read", kind: "builtin", calls: 1 }],
      startedAtMs: 5,
      endedAtMs: 6,
      toolSpans: [{ name: "Read", kind: "builtin", startedAtMs: 7, durationMs: 8, status: "succeeded" }],
      toolCallCount: 9,
      workItem: { key: "P-1", kind: "jira", statusCategory: "", title: "t", unknownProject: false, unresolvable: false },
      repo: "r",
    };
    const changed = (value: unknown): unknown => {
      if (typeof value === "string") return `${value}!`;
      if (typeof value === "number") return value + 1;
      if (Array.isArray(value)) return [...value, value.length > 0 && typeof value[0] === "object" ? { ...value[0] } : "extra"];
      if (value && typeof value === "object") return { ...value, __changed: true };
      return { __changed: true };
    };
    const keys = Object.keys(sample) as (keyof TaskNodeVM)[];
    expect(keys.length).toBeGreaterThan(30);
    for (const key of keys) {
      const prev = view([sample]);
      const next = reuseView(prev, view([{ ...sample, [key]: changed(sample[key]) }]));
      expect(next.tasks[0], `a change of "${key}" kept the old node`).not.toBe(prev.tasks[0]);
      expect(reuseView(prev, view([{ ...sample }])).tasks[0], `an unchanged "${key}" lost the node`).toBe(prev.tasks[0]);
    }
  });

  it("redraws only the card whose usage changed (FUG-29)", () => {
    const usage = (inputTokens: number, costMinor: number) => ({ inputTokens, outputTokens: 0, cachedTokens: 0, costMinor, currency: "USD" });
    const before = twelve.map((t, i) => (i === 5 ? { ...t, usage: usage(100, 3) } : t));
    const prev = view(before);
    const after = before.map((t, i) => (i === 5 ? { ...t, usage: usage(250, 7) } : { ...t }));
    const next = reuseView(prev, view(after));
    expect(next.tasks[5]).not.toBe(prev.tasks[5]);
    expect(next.tasks[5]?.usage?.inputTokens).toBe(250);
    expect(next.tasks.filter((t, i) => t === prev.tasks[i])).toHaveLength(11);
    const base = node("z");
    expect(revisionKey({ ...base, usage: null })).not.toBe(revisionKey({ ...base, usage: usage(0, 0) }));
  });
});

describe("member rows", () => {
  const line = (channelSeq: number, extra: Partial<ChannelLineVM>): ChannelLineVM => ({
    channelSeq,
    kind: "message",
    senderKind: "agent",
    senderTaskId: "",
    recipientTaskId: "",
    threadRoot: "",
    attempt: 1,
    sourceSeq: 0,
    createdAtMs: 0,
    content: "",
    ...extra,
  });

  it("gives each agent its newest line and the last message it received", () => {
    const lines = [
      line(1, { senderTaskId: "a" }),
      line(2, { senderKind: "user", recipientTaskId: "a" }),
      line(3, { senderTaskId: "b" }),
      line(4, { senderKind: "user", recipientTaskId: "a" }),
    ];
    const rows = memberRows([node("a", { lastChannelSeq: 1 }), node("b"), node("c")], lines);
    expect(rows[0]).toMatchObject({ receivedSeq: 4 });
    expect(rows[0]?.latest?.channelSeq).toBe(1);
    expect(rows[1]?.latest?.channelSeq).toBe(3);
    expect(rows[2]).toMatchObject({ latest: undefined, receivedSeq: 0 });
  });
});
