import { describe, expect, it } from "vitest";
import { item } from "./fixtures";
import { isHookNotice, summarizeHook } from "./hookModel";
import { inspectRow, summaryLabel } from "./rowSpec";
import { buildRows, groupEntries, groupRunning } from "./turnModel";

const hook = (
  n: number,
  over: { level?: string; event?: string; outcome?: string; exitCode?: number; answered?: boolean; text?: string; name?: string; turnId?: string } = {},
) =>
  item({
    id: `h${n}`,
    kind: "notice",
    sequence: n,
    turnId: over.turnId,
    meta: { code: "hook", level: over.level ?? "info", status: "" },
    view: {
      text: over.text ?? "{}\n",
      hook: {
        name: over.name ?? "SessionStart:startup",
        event: over.event ?? "SessionStart",
        outcome: over.outcome ?? "success",
        exitCode: over.exitCode ?? 0,
        answered: over.answered ?? true,
      },
    },
  });

describe("hook notices", () => {
  it("recognizes only a notice with the hook code", () => {
    expect(isHookNotice(hook(1))).toBe(true);
    expect(isHookNotice(item({ id: "n", kind: "notice", sequence: 1, meta: { code: "status" } }))).toBe(false);
    expect(isHookNotice(item({ id: "t", kind: "tool_call", sequence: 1, meta: { code: "hook" } }))).toBe(false);
  });

  it("reads a successful hook as a quiet name with a check", () => {
    expect(summarizeHook(hook(1))).toMatchObject({
      name: "SessionStart · startup",
      event: "SessionStart",
      outcome: "ok",
      mark: "✓",
      failure: "",
      detail: "SessionStart · success · exit 0",
      output: "{}\n",
    });
  });

  it("reads a failed hook as danger with its exit code", () => {
    const failed = summarizeHook(hook(1, { level: "error", event: "PreToolUse", outcome: "error", exitCode: 2, text: "boom" }));
    expect(failed).toMatchObject({ outcome: "failed", mark: "✗", failure: "exit 2", output: "boom" });
  });

  it("falls back to the outcome when a failed hook has no non-zero exit code", () => {
    expect(summarizeHook(hook(1, { level: "error", event: "Stop", outcome: "timeout", exitCode: 0 })).failure).toBe("timeout");
    expect(summarizeHook(hook(1, { level: "error", event: "Stop", outcome: "", exitCode: 0 })).failure).toBe("failed");
  });

  it("marks a hook that never answered as unknown, not as a success", () => {
    const unknown = summarizeHook(hook(1, { outcome: "unknown", answered: false, text: "" }));
    expect(unknown).toMatchObject({ outcome: "unknown", mark: "?", markLabel: "no result", detail: "SessionStart · unknown" });
  });

  it("is a work row with the hook verb", () => {
    expect(inspectRow(hook(1))).toMatchObject({ verb: "hook", label: "Hook", query: "SessionStart · startup" });
    expect(summaryLabel("hook", 4)).toBe("Ran 4 hooks");
  });

  it("groups the hooks of one turn into one work group and folds four of them", () => {
    const rows = buildRows([
      item({ id: "u", kind: "user_message", sequence: 1 }),
      hook(2),
      hook(3),
      hook(4),
      hook(5),
      item({ id: "a", kind: "assistant_message", sequence: 6 }),
    ]);
    expect(rows.map((r) => r.type)).toEqual(["user", "work", "assistant"]);
    const group = rows[1];
    if (group?.type !== "work") throw new Error("expected a work group");
    expect(groupEntries(group.items)).toMatchObject([{ type: "summary", label: "Ran 4 hooks" }]);
    expect(groupRunning(group.items)).toBe(false);
  });

  it("groups hooks with the tools of the same turn and splits at a new turn", () => {
    const rows = buildRows([hook(1), item({ id: "tc", kind: "tool_call", sequence: 2, meta: { tool: "Read" } }), hook(3, { turnId: "t2" })]);
    expect(rows.map((r) => r.type)).toEqual(["work", "work"]);
  });

  it("keeps other notices as plain rows", () => {
    expect(buildRows([item({ id: "n", kind: "notice", sequence: 1, meta: { code: "status" } })]).map((r) => r.type)).toEqual(["other"]);
  });
});
