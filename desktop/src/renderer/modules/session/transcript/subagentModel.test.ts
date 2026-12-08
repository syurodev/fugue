import { describe, expect, it } from "vitest";
import { item } from "./fixtures";
import { backgroundAgents, backgroundAgentsLabel, subagentPhase, subagentStatusLine } from "./subagentModel";

const agent = (meta: Parameters<typeof item>[0]["meta"], id = "s1") => item({ id, kind: "subagent", sequence: 1, meta });

describe("subagentPhase", () => {
  it.each([
    [{ status: "running" }, "running"],
    [{ status: "pending" }, "running"],
    [{ status: "running", background: true }, "background"],
    [{ status: "succeeded", background: true }, "finished"],
    [{ status: "failed" }, "failed"],
    [{ status: "cancelled", background: true }, "stopped"],
    [{ status: "unknown", background: true }, "ended"],
  ] as const)("reads %j as %s", (meta, phase) => {
    expect(subagentPhase(agent(meta))).toBe(phase);
  });

  it("is null for an item that is not a subagent", () => {
    expect(subagentPhase(item({ id: "t1", kind: "tool_call", sequence: 1, meta: { tool: "Task", status: "running" } }))).toBeNull();
  });
});

describe("subagentStatusLine", () => {
  it("shows a background run with its tally, its time and its last tool", () => {
    const line = subagentStatusLine(agent({ status: "running", background: true, stepCount: 12, durationMillis: 182000, tool: "Bash" }));
    expect(line).toEqual({ text: "Running in background · 12 steps · 3m 2s · Bash", danger: false });
  });

  it("says one step in the singular and leaves out what is not known yet", () => {
    expect(subagentStatusLine(agent({ status: "running", background: true, stepCount: 1 }))?.text).toBe("Running in background · 1 step");
    expect(subagentStatusLine(agent({ status: "pending", background: true }))?.text).toBe("Running in background");
  });

  it("ends as Finished, Failed or Stopped without the last tool", () => {
    expect(subagentStatusLine(agent({ status: "succeeded", background: true, stepCount: 7, durationMillis: 93000, tool: "Bash" }))?.text).toBe(
      "Finished · 7 steps · 1m 33s",
    );
    expect(subagentStatusLine(agent({ status: "failed", stepCount: 2 }))).toEqual({ text: "Failed · 2 steps", danger: true });
    expect(subagentStatusLine(agent({ status: "cancelled", background: true }))?.text).toBe("Stopped");
  });

  it("leaves a foreground run to the plain running text and the step badge", () => {
    expect(subagentStatusLine(agent({ status: "running", stepCount: 4 }))).toBeNull();
  });
});

describe("background agents", () => {
  const items = [
    agent({ status: "running", background: true }, "a"),
    agent({ status: "running" }, "b"),
    agent({ status: "running", background: true }, "c"),
    agent({ status: "succeeded", background: true }, "d"),
  ];

  it("counts only the subagents still running detached, oldest first", () => {
    expect(backgroundAgents(items).map((i) => i.id)).toEqual(["a", "c"]);
  });

  it("words the count for the indicator", () => {
    expect(backgroundAgentsLabel(2)).toBe("2 agents running in background");
    expect(backgroundAgentsLabel(1)).toBe("1 agent running in background");
    expect(backgroundAgentsLabel(0)).toBe("");
  });
});
