import { describe, expect, it } from "vitest";
import { GRAPH_NODE_WIDTH, layoutTeamGraph } from "./teamGraphModel";
import type { TaskNodeVM } from "./teamTypes";

const task = (id: string, parent: string, state = "running"): TaskNodeVM => ({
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
  state,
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
});

const TASKS = [task("lead", ""), task("a", "lead"), task("b", "lead", "failed"), task("b1", "b"), task("c", "lead", "asking")];

describe("team graph layout (DA-E13)", () => {
  it("gives each leaf its own slot and centres a parent over its children", () => {
    const at = new Map(layoutTeamGraph(TASKS, new Set()).placements.map((p) => [p.node.taskId, p]));
    const slot = GRAPH_NODE_WIDTH + 28;
    expect(at.get("a")?.x).toBe(0);
    expect(at.get("b1")?.x).toBe(slot);
    expect(at.get("b")?.x).toBe(slot);
    expect(at.get("c")?.x).toBe(2 * slot);
    expect(at.get("lead")?.x).toBe(slot);
    expect(at.get("lead")?.y).toBe(0);
    expect((at.get("b1")?.y ?? 0) > (at.get("b")?.y ?? 0)).toBe(true);
  });

  it("links each node to its parent and tints the link by the child's state", () => {
    const links = layoutTeamGraph(TASKS, new Set()).links;
    expect(links.map((l) => `${l.source}>${l.target}:${l.tone}`).sort()).toEqual(["b>b1:info", "lead>a:info", "lead>b:danger", "lead>c:warning"]);
  });

  it("hides a collapsed subtree but keeps the node and how many it hides", () => {
    const g = layoutTeamGraph(TASKS, new Set(["b"]));
    expect(g.placements.map((p) => p.node.taskId)).not.toContain("b1");
    expect(g.placements.find((p) => p.node.taskId === "b")).toMatchObject({ collapsed: true, childCount: 1 });
    expect(g.links.map((l) => l.target)).not.toContain("b1");
  });

  it("lays out nothing for no tasks", () => {
    expect(layoutTeamGraph([], new Set())).toEqual({ placements: [], links: [] });
  });
});
