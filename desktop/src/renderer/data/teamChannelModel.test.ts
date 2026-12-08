import { describe, expect, it } from "vitest";
import {
  applyMention,
  approvalRequestOf,
  canReceive,
  channelReferences,
  channelThreads,
  firstUnreadIndex,
  kindTag,
  matchesThreadFilter,
  mentionSuggestions,
  mergeLines,
  messageTarget,
  modelChannel,
  recipientLabel,
  resolveMention,
  roleName,
  senderLabel,
  threadRootOf,
  threadStatus,
  trailingMention,
} from "./teamChannelModel";
import type { ChannelLineVM, TaskNodeVM } from "./teamTypes";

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
  goal: `goal of ${taskId}`,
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

const line = (channelSeq: number, extra: Partial<ChannelLineVM> = {}): ChannelLineVM => ({
  channelSeq,
  kind: "message",
  senderKind: "agent",
  senderTaskId: "t1.a",
  recipientTaskId: "",
  threadRoot: "",
  attempt: 1,
  sourceSeq: channelSeq,
  createdAtMs: 0,
  content: `line ${channelSeq}`,
  ...extra,
});

const TASKS: readonly TaskNodeVM[] = [
  node("t1.lead", { hierarchyRole: "lead", catalogRole: "" }),
  node("t1.mgr", { parentTaskId: "t1.lead", hierarchyRole: "team_manager", catalogRole: "Backend Manager" }),
  node("t1.api", { parentTaskId: "t1.mgr", catalogRole: "api" }),
  node("t1.api~r2", { parentTaskId: "t1.mgr", catalogRole: "api", attempt: 2, retryOf: "t1.api" }),
  node("t1.docs", { parentTaskId: "t1.lead", catalogRole: "docs", state: "asking" }),
];

describe("mergeLines", () => {
  it("keeps paged history, replaces a replayed line by its number and sorts oldest first", () => {
    const merged = mergeLines([line(3), line(1)], [line(2), line(3, { content: "replayed" })]);
    expect(merged.map((l) => [l.channelSeq, l.content])).toEqual([
      [1, "line 1"],
      [2, "line 2"],
      [3, "replayed"],
    ]);
  });

  it("returns the same array when nothing was delivered", () => {
    const held = [line(1)];
    expect(mergeLines(held, [])).toBe(held);
  });
});

describe("threads", () => {
  it("shares one thread between a task and its retries, newest attempt shown", () => {
    expect(threadRootOf("t1.api~r2")).toBe("t1.api");
    expect(threadRootOf("t1.api~rx")).toBe("t1.api~rx");
    expect(threadRootOf("~r2")).toBe("~r2");
    const threads = channelThreads(TASKS);
    expect(threads.map((t) => [t.id, t.node.taskId, t.depth])).toEqual([
      ["t1.lead", "t1.lead", 0],
      ["t1.mgr", "t1.mgr", 0],
      ["t1.api", "t1.api~r2", 1],
      ["t1.docs", "t1.docs", 0],
    ]);
  });

  it("maps a state to its badge and filters by it", () => {
    expect(threadStatus("asking")).toEqual({ label: "Needs you", tone: "warning" });
    expect(threadStatus("checking").tone).toBe("info");
    expect(threadStatus("stopped").label).toBe("Stopped");
    expect(threadStatus("").label).toBe("Unknown");
    expect(matchesThreadFilter("asking", "asking")).toBe(true);
    expect(matchesThreadFilter("failed", "running")).toBe(false);
    expect(matchesThreadFilter("running", "integrating")).toBe(true);
    expect(matchesThreadFilter("all", "anything")).toBe(true);
  });

  it("tags a line by kind and gives an ordinary message no tag", () => {
    expect(kindTag("message")).toBeNull();
    expect(kindTag("")).toBeNull();
    expect(kindTag("stall")).toEqual({ text: "stall", tone: "warning" });
    expect(kindTag("failed")?.tone).toBe("danger");
    expect(kindTag("result")?.tone).toBe("success");
  });
});

describe("modelChannel (DA-E13)", () => {
  const lines = [
    line(1, { threadRoot: "" }),
    line(2, { threadRoot: "t1.api", senderTaskId: "t1.api" }),
    line(3, { threadRoot: "t1.api", senderKind: "user" }),
    line(4, { threadRoot: "t1.docs", senderTaskId: "t1.docs", kind: "approval", content: "approval request req-9 for docs" }),
  ];

  it("shows every line in the general channel and only the thread's lines in a thread, with replies and unread per thread", () => {
    const general = modelChannel(lines, TASKS, {}, "");
    expect(general.lines.map((l) => l.channelSeq)).toEqual([1, 2, 3, 4]);
    expect(general.replies.get("t1.api")).toBe(2);
    expect(general.unread.get("t1.api")).toBe(1); // the user's own line is never unread
    expect(general.unread.get("")).toBe(1);
    const thread = modelChannel(lines, TASKS, { "t1.api": 2 }, "t1.api");
    expect(thread.lines.map((l) => l.channelSeq)).toEqual([2, 3]);
    expect(thread.unread.get("t1.api")).toBeUndefined();
  });

  it("finds the first line the user has not read and not written", () => {
    expect(firstUnreadIndex(lines, 0)).toBe(0);
    expect(firstUnreadIndex(lines, 1)).toBe(1);
    expect(firstUnreadIndex(lines, 2)).toBe(3);
    expect(firstUnreadIndex(lines, 4)).toBe(-1);
  });

  it("names the sender and the recipient by role and the user as You", () => {
    const m = modelChannel(lines, TASKS, {}, "");
    expect(senderLabel(line(9, { senderTaskId: "t1.docs" }), m.byTask)).toBe("docs");
    expect(senderLabel(line(9, { senderKind: "user" }), m.byTask)).toBe("You");
    expect(senderLabel(line(9, { senderKind: "watchdog" }), m.byTask)).toBe("Watchdog");
    expect(senderLabel(line(9, { senderKind: "system" }), m.byTask)).toBe("Fugue");
    expect(senderLabel(line(9, { senderTaskId: "gone" }), m.byTask)).toBe("Lead");
    expect(recipientLabel(line(9, { recipientTaskId: "t1.docs" }), m.byTask)).toBe("docs");
    expect(recipientLabel(line(9), m.byTask)).toBe("");
    expect(roleName(TASKS[0] as TaskNodeVM)).toBe("Lead");
  });

  it("reads the request id of an approval line and nothing from other kinds", () => {
    expect(approvalRequestOf(lines[3] as ChannelLineVM)).toBe("req-9");
    expect(approvalRequestOf(line(5, { content: "approval request req-1" }))).toBe("");
  });
});

describe("#n references", () => {
  it("reads each #n once, ignoring punctuation and non-numbers", () => {
    expect(channelReferences("see #12, #7. and (#12) but not #x #0 #-1 a#3")).toEqual([12, 7]);
    expect(channelReferences("")).toEqual([]);
  });
});

describe("@mentions (DA-E13)", () => {
  const threads = channelThreads(TASKS);

  it("resolves a role, a task id and a thread id, and refuses a missing or ambiguous name", () => {
    expect(resolveMention("API", threads)).toBe("t1.api~r2");
    expect(resolveMention("t1.docs", threads)).toBe("t1.docs");
    expect(resolveMention("t1.api", threads)).toBe("t1.api~r2");
    expect(resolveMention("nobody", threads)).toBe("");
    const twins = channelThreads([node("a.x", { catalogRole: "dev" }), node("a.y", { catalogRole: "dev" })]);
    expect(resolveMention("dev", twins)).toBe("");
    expect(resolveMention("a.y", twins)).toBe("a.y");
  });

  it("uses the task id for a role with spaces", () => {
    expect(resolveMention("t1.mgr", threads)).toBe("t1.mgr");
    expect(resolveMention("backend", threads)).toBe("");
  });

  it("routes by the first mention; no mention leaves routing to the host; an unknown mention is a problem", () => {
    expect(messageTarget("@docs please update", threads)).toEqual({ toTaskId: "t1.docs", problem: "" });
    expect(messageTarget("hello @docs, and @api", threads).toTaskId).toBe("t1.docs");
    expect(messageTarget("no mention here", threads)).toEqual({ toTaskId: "", problem: "" });
    expect(messageTarget("@ghost hi", threads).problem).not.toBe("");
  });

  it("completes the trailing mention from a suggestion list that skips nothing it should show", () => {
    expect(trailingMention("hello @do")).toEqual({ start: 6, query: "do" });
    expect(trailingMention("hello")).toBeNull();
    expect(trailingMention("hello @do ")).toBeNull();
    expect(mentionSuggestions("do", threads).map((t) => t.id)).toEqual(["t1.docs"]);
    expect(mentionSuggestions("", threads)).toHaveLength(threads.length);
    expect(applyMention("hello @do", node("t1.docs", { catalogRole: "docs" }))).toBe("hello @docs ");
    expect(applyMention("", node("t1.docs", { catalogRole: "docs" }))).toBe("@docs ");
  });

  it("offers no message to a finished agent", () => {
    expect(canReceive("running")).toBe(true);
    for (const s of ["done", "failed", "stopped", "cancelled"]) expect(canReceive(s)).toBe(false);
  });
});
