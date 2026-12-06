import { describe, expect, it } from "vitest";
import { item } from "./fixtures";
import { groupEntries } from "./turnModel";

describe("groupEntries subagent nesting (FUG-197)", () => {
  it("groups child tool items under their parent Task subagent row by taskId", () => {
    const parent = item({ id: "t-parent", sequence: 1, kind: "tool_call", meta: { tool: "Task", taskId: "task-1", status: "running" } });
    const child1 = item({ id: "t-c1", sequence: 2, kind: "tool_call", meta: { tool: "Read", taskId: "task-1" } });
    const child2 = item({ id: "t-c2", sequence: 3, kind: "tool_call", meta: { tool: "Grep", taskId: "task-1" } });
    const unrelated = item({ id: "t-other", sequence: 4, kind: "tool_call", meta: { tool: "Bash", taskId: "task-2" } });

    const entries = groupEntries([parent, child1, child2, unrelated]);
    expect(entries).toHaveLength(2);
    expect(entries[0]).toMatchObject({
      type: "item",
      key: "t-parent",
      item: parent,
      children: [child1, child2],
    });
    expect(entries[1]).toMatchObject({
      type: "item",
      key: "t-other",
      item: unrelated,
    });
  });

  it("does not fold parent subagent rows that have nested children into a summary", () => {
    const parents = [1, 2, 3, 4].map((n) => item({ id: `p-${n}`, sequence: n, kind: "tool_call", meta: { tool: "Task", taskId: `task-${n}` } }));
    const child = item({ id: "c-1", sequence: 5, kind: "tool_call", meta: { tool: "Read", taskId: "task-1" } });
    const entries = groupEntries([...parents, child]);
    expect(entries.every((e) => e.type === "item")).toBe(true);
    expect(entries[0]).toMatchObject({ type: "item", key: "p-1", children: [child] });
  });
});
