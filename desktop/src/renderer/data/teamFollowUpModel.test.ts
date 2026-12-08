import { describe, expect, it } from "vitest";
import {
  canFollowUp,
  counterText,
  FINAL_REVIEW_NOTICE,
  FOLLOW_UP_MAX_BYTES,
  followUpDraft,
  followUpLabel,
  followUpOfLine,
  parseScope,
  reasonLabel,
  scopeToText,
  utf8Bytes,
} from "./teamFollowUpModel";
import { buildTree, flattenTree } from "./teamTreeModel";
import type { TaskNodeVM } from "./teamTypes";

const task = (taskId: string, extra: Partial<TaskNodeVM> = {}): TaskNodeVM => ({
  taskId,
  parentTaskId: "t.lead",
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
  state: "done",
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

describe("follow up button", () => {
  it("shows only for a done task while the team is active or in final review", () => {
    for (const state of ["done", "running", "failed", "stopped", "unknown", "asking", "queued"]) {
      expect(canFollowUp({ state }, "active")).toBe(state === "done");
      expect(canFollowUp({ state }, "final_review")).toBe(state === "done");
    }
    for (const team of ["proposed", "ended", "merged", "cancelled", "failed", ""]) expect(canFollowUp({ state: "done" }, team)).toBe(false);
  });
});

describe("message bytes", () => {
  it("counts UTF-8 bytes, not characters", () => {
    expect(utf8Bytes("abc")).toBe(3);
    expect(utf8Bytes("é")).toBe(2);
    expect(utf8Bytes("日本")).toBe(6);
    expect(utf8Bytes("😀")).toBe(4);
    expect(counterText(12)).toBe("12 / 4096 bytes");
  });

  it("refuses an empty or blank message and one over 4096 bytes, and allows exactly 4096", () => {
    expect(followUpDraft("", "").problem).toBe("empty");
    expect(followUpDraft(" \n\t", "").submittable).toBe(false);
    expect(followUpDraft("a".repeat(FOLLOW_UP_MAX_BYTES), "")).toMatchObject({ bytes: 4096, problem: null, submittable: true });
    expect(followUpDraft("a".repeat(FOLLOW_UP_MAX_BYTES + 1), "")).toMatchObject({ problem: "too_large", submittable: false });
    // 2049 two-byte characters are 2049 characters but 4098 bytes.
    expect(followUpDraft("é".repeat(2049), "").problem).toBe("too_large");
    expect(followUpDraft("é".repeat(2048), "").problem).toBeNull();
  });
});

describe("write scope", () => {
  it("defaults to the old task's scope, one path per line", () => {
    expect(scopeToText(["internal/tasks/**", "proto/**"])).toBe("internal/tasks/**\nproto/**");
    expect(scopeToText([])).toBe("");
  });

  it("parses one path per line: trimmed, no blank lines, no repeats, CRLF accepted", () => {
    expect(parseScope("  a/** \r\n\r\nb/*\n a/** \n")).toEqual(["a/**", "b/*"]);
    expect(parseScope("")).toEqual([]);
    expect(followUpDraft("go", "x\ny").scope).toEqual(["x", "y"]);
  });
});

describe("final review sentence", () => {
  it("is the exact sentence of the design", () => {
    expect(FINAL_REVIEW_NOTICE).toBe("The team will go back to work; the lead receives this message");
  });
});

describe("labels", () => {
  it("maps every fixed reason to a short English label and hides an unknown code", () => {
    expect(reasonLabel("no_handle")).toBe("no session id kept");
    expect(reasonLabel("vendor_cannot")).toBe("this vendor cannot resume");
    expect(reasonLabel("stop_unproved")).toBe("old process not proven stopped");
    expect(reasonLabel("worktree_missing")).toBe("old worktree is gone");
    expect(reasonLabel("worktree_dirty")).toBe("old worktree has uncommitted changes");
    expect(reasonLabel("session_active")).not.toBe("");
    expect(reasonLabel("account_unavailable")).not.toBe("");
    expect(reasonLabel("<b>x</b>")).toBe("");
  });

  it("says same agent for resumed, and new agent with the reason for fresh", () => {
    expect(followUpLabel({ followUpMode: "resumed", followUpReason: "" })).toEqual({ text: "same agent", mode: "resumed" });
    expect(followUpLabel({ followUpMode: "fresh", followUpReason: "no_handle" })).toEqual({ text: "new agent · no session id kept", mode: "fresh" });
    expect(followUpLabel({ followUpMode: "fresh", followUpReason: "" })?.text).toBe("new agent");
    expect(followUpLabel({ followUpMode: "", followUpReason: "" })).toBeNull();
  });

  it("names the old task in the follow-up line and points at it", () => {
    const old = task("t.docs", { name: "Register" });
    const next = task("t.docs.f1", { followUpOf: "t.docs" });
    expect(followUpOfLine(next, [old, next])).toEqual({ text: "follow-up of Register", targetId: "t.docs" });
    expect(followUpOfLine(task("t.x", { followUpOf: "t.gone" }), [old])).toEqual({ text: "follow-up of t.gone", targetId: "" });
    expect(followUpOfLine(old, [old])).toBeNull();
  });

  it("keeps a message that looks like markup as plain text", () => {
    const old = task("t.docs", { name: "<img src=x onerror=alert(1)>" });
    expect(followUpOfLine(task("t.f", { followUpOf: "t.docs" }), [old])?.text).toBe("follow-up of <img src=x onerror=alert(1)>");
  });
});

describe("placement", () => {
  it("puts a follow-up directly under the done task it continues, before later siblings", () => {
    const tasks = [
      task("t.lead", { parentTaskId: "", state: "running" }),
      task("t.a"),
      task("t.b"),
      task("t.a.f1", { followUpOf: "t.a", followUpMode: "resumed" }),
    ];
    expect(flattenTree(buildTree(tasks), new Set()).map((r) => r.node.taskId)).toEqual(["t.lead", "t.a", "t.a.f1", "t.b"]);
  });

  it("places a follow-up of a follow-up after its own origin", () => {
    const tasks = [
      task("t.lead", { parentTaskId: "", state: "running" }),
      task("t.a"),
      task("t.b"),
      task("t.a.f2", { followUpOf: "t.a.f1" }),
      task("t.a.f1", { followUpOf: "t.a" }),
    ];
    expect(flattenTree(buildTree(tasks), new Set()).map((r) => r.node.taskId)).toEqual(["t.lead", "t.a", "t.a.f1", "t.a.f2", "t.b"]);
  });
});
