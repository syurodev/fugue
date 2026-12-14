import { describe, expect, it } from "vitest";
import type { SubagentRun } from "../transcript/subagentSlotModel";
import { buildSubagentAvatars, SUBAGENT_TINTS, subagentTooltip, tintOf } from "./subagentAvatarModel";

function run(id: string, over: Partial<SubagentRun> = {}): SubagentRun {
  return { id, title: `Task ${id}`, phase: "ended", danger: false, ...over } as SubagentRun;
}
const runs = (n: number) => Array.from({ length: n }, (_, i) => run(`r${i}`));

describe("buildSubagentAvatars", () => {
  it.each([
    [1, 1, 0],
    [2, 2, 0],
    [3, 3, 0],
    [4, 3, 1],
    [12, 3, 9],
  ])("%i runs show %i avatars and overflow %i", (n, shown, overflow) => {
    const group = buildSubagentAvatars(runs(n), n);
    expect(group.avatars).toHaveLength(shown);
    expect(group.overflow).toBe(overflow);
  });

  it("keeps the run order and uses the first letter of the title", () => {
    const group = buildSubagentAvatars([run("a", { title: "explore repo" }), run("b", { title: "  Zed" })], 2);
    expect(group.avatars.map((a) => a.key)).toEqual(["a", "b"]);
    expect(group.avatars.map((a) => a.initial)).toEqual(["E", "Z"]);
  });

  it("maps phase and danger to the status", () => {
    const group = buildSubagentAvatars(
      [run("a", { phase: "running" }), run("b", { phase: "background" }), run("c", { phase: "ended", danger: true }), run("d", { phase: "ended" })],
      4,
    );
    expect(group.avatars.map((a) => a.status)).toEqual(["active", "active", "danger"]);
    expect(group.overflow).toBe(1);
    expect(buildSubagentAvatars([run("d")], 1).avatars[0]?.status).toBe("none");
  });

  it("gives a blank title an empty initial and a stable tint per id", () => {
    const a = buildSubagentAvatars([run("x", { title: "  " })], 1).avatars[0];
    expect(a?.initial).toBe("");
    expect(a?.tint).toBe(tintOf("x"));
    expect(tintOf("x")).toBe(tintOf("x"));
    expect(SUBAGENT_TINTS).toContain(tintOf("anything"));
  });

  it("fills missing runs with neutral placeholders so the count stays right", () => {
    const group = buildSubagentAvatars([run("a")], 5);
    expect(group.avatars).toHaveLength(3);
    expect(group.overflow).toBe(2);
    expect(group.avatars[1]).toEqual({ key: "placeholder-1", initial: "", status: "none" });
    expect(buildSubagentAvatars([], 2).avatars).toHaveLength(2);
  });

  it("returns nothing for a zero total", () => {
    expect(buildSubagentAvatars([], 0)).toEqual({ avatars: [], overflow: 0 });
  });
});

describe("subagentTooltip", () => {
  it("joins the headline and the counts", () => {
    expect(subagentTooltip({ total: 9, activeCount: 2, headline: "Explore the repo" })).toBe("Explore the repo · 2 running, 9 total");
    expect(subagentTooltip({ total: 2, activeCount: 0, headline: "Check guard" })).toBe("Check guard · 2 total");
  });
});
