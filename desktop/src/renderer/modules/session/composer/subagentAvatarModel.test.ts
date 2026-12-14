import { describe, expect, it } from "vitest";
import type { SubagentRun } from "../transcript/subagentSlotModel";
import { buildSubagentAvatars, failedCount, subagentAriaLabel, subagentTooltip } from "./subagentAvatarModel";

function run(id: string, over: Partial<SubagentRun> = {}): SubagentRun {
  return { id, title: `Task ${id}`, phase: "ended", danger: false, ...over } as SubagentRun;
}
const runs = (n: number) => Array.from({ length: n }, (_, i) => run(`r${i}`));
const build = (r: readonly SubagentRun[], total = r.length) => buildSubagentAvatars(r, total, r.filter((x) => x.phase !== "ended").length);

describe("buildSubagentAvatars", () => {
  it.each([
    [1, 1, 0],
    [2, 2, 0],
    [3, 3, 0],
    [4, 3, 1],
    [12, 3, 9],
  ])("%i runs show %i avatars and overflow %i", (n, shown, overflow) => {
    const group = build(runs(n));
    expect(group.avatars).toHaveLength(shown);
    expect(group.overflow).toBe(overflow);
    expect(group.overflowLabel).toBe(`+${overflow}`);
  });

  it("caps the overflow label at 99+", () => {
    expect(build(runs(102)).overflowLabel).toBe("+99");
    expect(build(runs(103)).overflowLabel).toBe("99+");
    expect(build(runs(103)).overflow).toBe(100);
  });

  it("keeps the run order and uses the first letter of the title", () => {
    const group = build([run("a", { title: "explore repo" }), run("b", { title: "  Zed" })]);
    expect(group.avatars.map((a) => a.key)).toEqual(["a", "b"]);
    expect(group.avatars.map((a) => a.initial)).toEqual(["E", "Z"]);
  });

  it("skips leading punctuation and emoji, keeps digits, and falls back to no initial", () => {
    const initials = ['"quoted"', "🚀 launch", "3d render", "ßeta", "---", ""].map((title) => build([run("x", { title })]).avatars[0]?.initial);
    expect(initials).toEqual(["Q", "L", "3", "ß", "", ""]);
  });

  it("maps phase and danger to the status, and active wins over danger", () => {
    const group = build([
      run("a", { phase: "running", danger: true }),
      run("b", { phase: "background" }),
      run("c", { phase: "ended", danger: true }),
      run("d", { phase: "ended" }),
    ]);
    expect(group.avatars.map((a) => a.status)).toEqual(["active", "active", "danger"]);
    expect(build([run("d")]).avatars[0]?.status).toBe("none");
  });

  it("gives a stable, non-status tint per id", () => {
    const tint = (id: string) => build([run(id)]).avatars[0]?.tint;
    expect(tint("x")).toBe(tint("x"));
    for (const id of ["a", "b", "c", "d", "e", "f", "g", "h"]) expect(["teal", "blue", "violet", "pink"]).toContain(tint(id));
  });

  it("fills missing runs with placeholders and marks as many active as the count needs", () => {
    const group = buildSubagentAvatars([run("a")], 5, 2);
    expect(group.avatars).toHaveLength(3);
    expect(group.overflow).toBe(2);
    expect(group.avatars[0]?.status).toBe("none");
    expect(group.avatars[1]).toEqual({ key: "placeholder-1", initial: "", status: "active" });
    expect(group.avatars[2]).toEqual({ key: "placeholder-2", initial: "", status: "active" });
    expect(buildSubagentAvatars([], 2, 0).avatars.map((a) => a.status)).toEqual(["none", "none"]);
    expect(buildSubagentAvatars([], 2, 2).avatars.map((a) => a.status)).toEqual(["active", "active"]);
  });

  it("returns nothing for a zero total", () => {
    expect(buildSubagentAvatars([], 0, 0)).toEqual({ avatars: [], overflow: 0, overflowLabel: "+0" });
  });
});

describe("failedCount, tooltip and aria-label", () => {
  const list = [run("a", { phase: "running", danger: true }), run("b", { danger: true }), run("c"), run("d", { danger: true }), run("e", { danger: true })];

  it("counts ended failed runs over every run, not the visible ones", () => {
    expect(failedCount(list)).toBe(3);
    expect(failedCount(runs(4))).toBe(0);
  });

  it("adds the failed count to the tooltip only when above zero", () => {
    expect(subagentTooltip({ total: 9, activeCount: 2, headline: "Explore the repo" }, 0)).toBe("Explore the repo · 2 running, 9 total");
    expect(subagentTooltip({ total: 9, activeCount: 2, headline: "Explore the repo" }, 3)).toBe("Explore the repo · 2 running, 9 total, 3 failed");
    expect(subagentTooltip({ total: 2, activeCount: 0, headline: "Check guard" }, 1)).toBe("Check guard · 2 total, 1 failed");
  });

  it("truncates a long headline", () => {
    const text = subagentTooltip({ total: 1, activeCount: 0, headline: "x".repeat(200) }, 0);
    expect(text).toBe(`${"x".repeat(79)}… · 1 total`);
  });

  it("keeps the old aria-label when nothing failed and adds the failed count otherwise", () => {
    expect(subagentAriaLabel({ total: 5, activeCount: 1 }, 0)).toBe("1 running subagent, 5 total. Open subagents");
    expect(subagentAriaLabel({ total: 1, activeCount: 0 }, 0)).toBe("1 subagent. Open subagents");
    expect(subagentAriaLabel({ total: 5, activeCount: 2 }, 3)).toBe("2 running subagents, 5 total, 3 failed. Open subagents");
    expect(subagentAriaLabel({ total: 3, activeCount: 0 }, 1)).toBe("3 subagents, 1 failed. Open subagents");
  });
});
