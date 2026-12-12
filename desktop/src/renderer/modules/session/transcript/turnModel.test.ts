import { describe, expect, it } from "vitest";
import { item } from "./fixtures";
import { placeLiveTurn } from "./liveTurn";
import { buildRows, currentStep, groupEntries, isEmptyReasoning } from "./turnModel";

let n = 0;
const next = () => ++n;
const bash = (turnId = "t1") => item({ id: `b${next()}`, kind: "tool_call", sequence: n, turnId, meta: { tool: "Bash" }, view: { input: '{"command":"ls"}' } });
/** Claude's thinking block: a signature but no text, no duration. */
const empty = (turnId = "t1") => item({ id: `e${next()}`, kind: "reasoning", sequence: n, turnId, meta: { reasoningState: "plain" } });
const thought = (text: string, extra: Parameters<typeof item>[0]["meta"] = {}) =>
  item({ id: `r${next()}`, kind: "reasoning", sequence: n, meta: { reasoningState: "plain", durationMillis: 4000, ...extra }, view: { text } });
const message = () => item({ id: `a${next()}`, kind: "assistant_message", sequence: n });

describe("reasoning inside the rows of a turn (FUG-206)", () => {
  it("replays the ladder turn from the host log as four rows", () => {
    n = 0;
    const turn = [...[1, 2, 3, 4, 5].flatMap(() => [empty(), bash()]), message(), bash(), bash(), empty(), bash(), bash(), empty(), message()];
    const rows = buildRows(turn);
    expect(rows.map((r) => r.type)).toEqual(["work", "assistant", "work", "assistant"]);
    expect(rows[0]).toMatchObject({ items: { length: 5 } });
    // The empty thought between the Bash calls neither shows nor splits the run of four.
    const second = rows[2];
    if (second?.type !== "work") throw new Error("expected a work row");
    expect(groupEntries(second.items).map((e) => e.type)).toEqual(["summary"]);
  });

  it("drops a finished thought with no text, no duration and no redaction, and keeps a streaming one", () => {
    n = 0;
    expect(isEmptyReasoning(empty())).toBe(true);
    expect(isEmptyReasoning(thought("", { durationMillis: 0, reasoningState: "redacted" }))).toBe(false);
    expect(isEmptyReasoning(thought("", { durationMillis: 3000 }))).toBe(false);
    const streaming = { ...empty(), streaming: { text: "", truncated: false, cutAt: 0, omittedBytes: 0, title: "", input: "", steps: [], files: [] } };
    expect(isEmptyReasoning(streaming)).toBe(false);
  });

  it("keeps a leading thought as its own row before the group", () => {
    n = 0;
    const rows = buildRows([thought("Check git.go first."), bash(), bash()]);
    expect(rows.map((r) => r.type)).toEqual(["reasoning", "work"]);
  });

  it("leaves a turn that only thinks and answers unchanged", () => {
    n = 0;
    const rows = buildRows([thought("Easy one."), message()]);
    expect(rows.map((r) => r.type)).toEqual(["reasoning", "assistant"]);
  });

  it("moves a thought with no work after it out of the group, behind it", () => {
    n = 0;
    const rows = buildRows([bash(), bash(), thought("Now I can answer."), message()]);
    expect(rows.map((r) => r.type)).toEqual(["work", "reasoning", "assistant"]);
    expect(rows[0]).toMatchObject({ items: { length: 2 } });
  });

  it("folds a thought with text into the group as an entry that ends a summary run", () => {
    n = 0;
    const rows = buildRows([bash(), bash(), thought("Why the second run failed."), bash(), bash()]);
    expect(rows.map((r) => r.type)).toEqual(["work"]);
    const group = rows[0];
    if (group?.type !== "work") throw new Error("expected a work row");
    expect(group.items).toHaveLength(5);
    expect(groupEntries(group.items).map((e) => (e.type === "item" ? e.item.kind : e.type))).toEqual([
      "tool_call",
      "tool_call",
      "reasoning",
      "tool_call",
      "tool_call",
    ]);
  });

  it("keeps a redacted thought inside the group", () => {
    n = 0;
    const rows = buildRows([bash(), thought("", { reasoningState: "redacted", durationMillis: 0 }), bash()]);
    expect(rows.map((r) => r.type)).toEqual(["work"]);
    expect(rows[0]).toMatchObject({ items: { length: 3 } });
  });

  it("closes the group at a turn boundary inside a run and starts the next turn's thought as its own row", () => {
    n = 0;
    const rows = buildRows([bash("t1"), thought("Second turn."), bash("t2"), bash("t2")]);
    expect(rows.map((r) => r.type)).toEqual(["work", "reasoning", "work"]);
  });

  it("names a streaming thought as the current step", () => {
    n = 0;
    const streaming = { ...thought(""), streaming: { text: "so", truncated: false, cutAt: 0, omittedBytes: 0, title: "", input: "", steps: [], files: [] } };
    expect(currentStep([bash(), streaming])).toBe("Thinking…");
  });

  it("keeps the live token counter on the group after a thought folded into it", () => {
    n = 0;
    const rows = buildRows([bash(), empty(), bash(), thought("Mid-turn note."), bash()]);
    expect(placeLiveTurn(rows, true, "", 120).tokensRowKey).toBe(rows[0]?.key);
  });
});

describe("items that draw nothing do not split a group (FUG-224)", () => {
  const invisible = (kind: "quota" | "usage" | "turn_diff", filesModified = 0) =>
    item({ id: `i${next()}`, kind, sequence: n, turnId: "t1", meta: { filesModified } });
  const groups = (items: Parameters<typeof buildRows>[0]) => buildRows(items).filter((r) => r.type === "work");

  it("keeps tool, quota, quota, tool in one group", () => {
    n = 0;
    const rows = buildRows([bash(), invisible("quota"), invisible("quota"), bash(), message()]);
    expect(rows.map((r) => r.type)).toEqual(["work", "assistant"]);
    expect(rows[0]).toMatchObject({ items: { length: 2 } });
  });

  it("keeps tool, usage, tool and tool, empty turn_diff, tool in one group each", () => {
    n = 0;
    expect(groups([bash(), invisible("usage"), bash()])).toHaveLength(1);
    expect(groups([bash(), invisible("turn_diff"), bash()])).toHaveLength(1);
  });

  it("still splits a group at a turn_diff that has file edits", () => {
    n = 0;
    const rows = buildRows([bash(), invisible("turn_diff", 2), bash()]);
    expect(rows.map((r) => r.type)).toEqual(["work", "other", "work"]);
  });
});

describe("subagent child items never leak into lead buildRows (FUG-254)", () => {
  it("filters child assistant_message, reasoning, and late background tool calls from lead rows", () => {
    n = 0;
    const parent = item({
      id: "toolu-sa-1",
      kind: "subagent",
      sequence: next(),
      turnId: "t1",
      meta: { status: "running", background: true, taskId: "agent-1" },
    });
    const childThought = item({
      id: "sa-thought-1",
      kind: "reasoning",
      sequence: next(),
      turnId: "t1",
      meta: { taskId: "toolu-sa-1", reasoningState: "plain" },
      view: { text: "Planning search" },
    });
    const childMsg = item({
      id: "sa-msg-1",
      kind: "assistant_message",
      sequence: next(),
      turnId: "t1",
      meta: { taskId: "toolu-sa-1" },
      view: { text: "Scanning src/" },
    });
    const sameTurnTool = item({
      id: "sa-tool-1",
      kind: "tool_call",
      sequence: next(),
      turnId: "t1",
      meta: { tool: "Grep", status: "succeeded", taskId: "toolu-sa-1" },
    });
    const leadReply = message();
    const lateBgTool = item({
      id: "sa-tool-2",
      kind: "tool_call",
      sequence: next(),
      turnId: "t1",
      meta: { tool: "Bash", status: "succeeded", taskId: "toolu-sa-1" },
    });

    const rows = buildRows([parent, childThought, childMsg, sameTurnTool, leadReply, lateBgTool]);
    expect(rows.map((r) => r.type)).toEqual(["work", "assistant"]);
    const entries = rows[0]?.type === "work" ? groupEntries(rows[0].items) : [];
    expect(entries).toHaveLength(1);
    expect(entries[0]).toMatchObject({ type: "item", key: "toolu-sa-1", children: [sameTurnTool] });
  });

  it("keeps child messages and thoughts out of lead rows when the parent subagent is not loaded", () => {
    n = 0;
    const childMsg = item({
      id: "orphan-msg",
      kind: "assistant_message",
      sequence: next(),
      turnId: "t1",
      meta: { taskId: "toolu-missing" },
      view: { text: "child text" },
    });
    const childThought = item({
      id: "orphan-thought",
      kind: "reasoning",
      sequence: next(),
      turnId: "t1",
      meta: { taskId: "toolu-missing", reasoningState: "plain" },
      view: { text: "child thought" },
    });
    expect(buildRows([childMsg, childThought, message()]).map((r) => r.type)).toEqual(["assistant"]);
  });
});

describe("compaction turns (FUG-270)", () => {
  const notice = (code: string, turnId: string, text = "") =>
    item({ id: `n${next()}`, kind: "notice", sequence: n, turnId, meta: { code, level: "info" }, view: { text } });
  const hook = (turnId: string) =>
    item({
      id: `h${next()}`,
      kind: "notice",
      sequence: n,
      turnId,
      meta: { code: "hook", level: "info" },
      view: { text: "{}\n", hook: { name: "SessionStart:compact", event: "SessionStart", outcome: "success", exitCode: 0, answered: true } },
    });
  const user = (turnId: string) => item({ id: `u${next()}`, kind: "user_message", sequence: n, turnId });

  it("shows no Worked group for a turn that only compacts, and keeps its hooks as rows", () => {
    n = 0;
    const turn = [user("t2"), notice("compacted", "t2", "Context compacted (27459 tokens before)"), hook("t2"), hook("t2"), hook("t2")];
    const rows = buildRows(turn);
    expect(rows.map((r) => r.type)).toEqual(["user", "other", "other", "other", "other"]);
  });

  it("treats a still-running compaction (status notice) as a compaction turn too", () => {
    n = 0;
    const rows = buildRows([user("t2"), notice("status", "t2", "compacting"), hook("t2")]);
    expect(rows.map((r) => r.type)).toEqual(["user", "other", "other"]);
  });

  it("keeps the Worked group of a compaction turn that also runs a tool", () => {
    n = 0;
    const rows = buildRows([user("t2"), notice("compacted", "t2"), hook("t2"), hook("t2"), bash("t2"), message()]);
    expect(rows.map((r) => r.type)).toEqual(["user", "other", "work", "assistant"]);
    expect(rows[2]).toMatchObject({ items: { length: 3 } });
  });

  it("still groups the startup hooks of a turn that does not compact", () => {
    n = 0;
    const rows = buildRows([user("t1"), hook("t1"), hook("t1"), message()]);
    expect(rows.map((r) => r.type)).toEqual(["user", "work", "assistant"]);
  });

  it("does not let one turn's compaction ungroup the hooks of another", () => {
    n = 0;
    const rows = buildRows([user("t1"), notice("compacted", "t1"), user("t2"), hook("t2"), message()]);
    expect(rows.map((r) => r.type)).toEqual(["user", "other", "user", "work", "assistant"]);
  });
});
