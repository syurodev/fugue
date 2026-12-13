import { describe, expect, it } from "vitest";
import type { RunResultVM } from "../../../data";
import { appendRun, applyRun, closeTab, NO_TABS, type ResultTab, selectTab, type TabsState, togglePin, withoutCursor, withPage } from "./resultTabs";

const result = (extra: Partial<RunResultVM> = {}): RunResultVM => ({
  columns: [{ name: "id", typeName: "int4", nullable: undefined, sourceSchema: "", sourceTable: "", sourceColumn: "" }],
  rows: [[{ kind: "int", text: "1", length: 0, truncated: false }]],
  hasMore: false,
  durationMs: 3,
  error: null,
  index: 0,
  kind: "read",
  start: 0,
  end: 8,
  warnings: [],
  cut: false,
  rowsAffected: null,
  notices: [],
  ...extra,
});

let n = 0;
const tab = (extra: Partial<ResultTab> = {}): ResultTab => {
  const r = extra.result ?? result();
  return {
    id: `t${++n}`,
    title: "Result 1",
    pinned: false,
    run: 1,
    queryId: "q1",
    sql: "SELECT 1",
    result: r,
    grid: { queryId: "q1", columns: r.columns, rows: [], hasMore: r.hasMore, capped: false, error: null },
    pageable: false,
    ...extra,
  };
};
const ids = (s: TabsState) => s.tabs.map((t) => t.id);

describe("the result tabs of a run", () => {
  it("a run replaces the tabs that are not pinned and shows the first new one", () => {
    const a = tab({ id: "a" });
    const b = tab({ id: "b" });
    const first = applyRun(NO_TABS, [a, b]);
    expect(ids(first)).toEqual(["a", "b"]);
    expect(first.activeId).toBe("a");
    const second = applyRun(first, [tab({ id: "c" })]);
    expect(ids(second)).toEqual(["c"]);
    expect(second.activeId).toBe("c");
  });

  it("keeps a pinned tab across runs, ahead of the new ones, and takes its cursor away", () => {
    const pinned = tab({ id: "p", pinned: true, pageable: true });
    const start: TabsState = { tabs: [tab({ id: "x" }), pinned], activeId: "x" };
    const next = applyRun(start, [tab({ id: "n1" }), tab({ id: "n2" })]);
    expect(ids(next)).toEqual(["p", "n1", "n2"]);
    expect(next.tabs[0]?.pageable).toBe(false);
    expect(next.tabs[0]?.pinned).toBe(true);
    expect(next.activeId).toBe("n1");
  });

  it("keeps two pinned tabs in the order they had, and a run with no tab keeps the shown one", () => {
    const start: TabsState = { tabs: [tab({ id: "p1", pinned: true }), tab({ id: "p2", pinned: true }), tab({ id: "u" })], activeId: "p2" };
    const next = applyRun(start, []);
    expect(ids(next)).toEqual(["p1", "p2"]);
    expect(next.activeId).toBe("p2");
    expect(applyRun({ tabs: [tab({ id: "u" })], activeId: "u" }, []).activeId).toBeNull();
  });

  it("pinning moves a tab behind the tabs already pinned, and unpinning puts it ahead of the others", () => {
    const start: TabsState = { tabs: [tab({ id: "a" }), tab({ id: "b" }), tab({ id: "c" })], activeId: "a" };
    const one = togglePin(start, "c");
    expect(ids(one)).toEqual(["c", "a", "b"]);
    expect(one.tabs[0]?.pinned).toBe(true);
    const two = togglePin(one, "b");
    expect(ids(two)).toEqual(["c", "b", "a"]);
    const back = togglePin(two, "c");
    expect(ids(back)).toEqual(["b", "c", "a"]);
    expect(back.tabs.find((t) => t.id === "c")?.pinned).toBe(false);
    expect(togglePin(start, "zzz")).toBe(start);
  });

  it("a pinned tab survives the next run, an unpinned one does not (the rule the pin icon stands for)", () => {
    let s = applyRun(NO_TABS, [tab({ id: "a" }), tab({ id: "b" })]);
    s = togglePin(s, "b");
    s = applyRun(s, [tab({ id: "c" })]);
    expect(ids(s)).toEqual(["b", "c"]);
    expect(s.tabs.map((t) => t.pinned)).toEqual([true, false]);
  });

  it("closing the shown tab shows its left neighbour, else the right one; a pinned tab can be closed", () => {
    const s: TabsState = { tabs: [tab({ id: "a", pinned: true }), tab({ id: "b" }), tab({ id: "c" })], activeId: "b" };
    expect(closeTab(s, "b").activeId).toBe("a");
    expect(closeTab({ ...s, activeId: "a" }, "a").activeId).toBe("b");
    expect(closeTab(s, "c").activeId).toBe("b");
    expect(ids(closeTab(s, "a"))).toEqual(["b", "c"]);
    expect(closeTab({ tabs: [tab({ id: "z" })], activeId: "z" }, "z").activeId).toBeNull();
    expect(closeTab(s, "nope")).toBe(s);
  });

  it("selects only a tab that exists", () => {
    const s: TabsState = { tabs: [tab({ id: "a" })], activeId: "a" };
    expect(selectTab(s, "b")).toBe(s);
    expect(selectTab({ tabs: [tab({ id: "a" }), tab({ id: "b" })], activeId: "a" }, "b").activeId).toBe("b");
  });

  it("a later run of the same Run All adds to the tabs and takes the cursor from the ones shown", () => {
    const s: TabsState = { tabs: [tab({ id: "a", pageable: true })], activeId: "a" };
    const next = appendRun(s, [tab({ id: "b", pageable: true })]);
    expect(ids(next)).toEqual(["a", "b"]);
    expect(next.tabs.map((t) => t.pageable)).toEqual([false, true]);
    expect(next.activeId).toBe("a");
  });

  it("pages are appended to the rows of a tab that can page, and the last page ends it", () => {
    const row = [{ kind: "int" as const, text: "2", length: 0, truncated: false }];
    const t = tab({ id: "p", pageable: true, result: result({ hasMore: true }) });
    const s: TabsState = { tabs: [t], activeId: "p" };
    const more = withPage(s, "p", { columns: [], rows: [row], hasMore: true, durationMs: 1, error: null });
    expect(more.tabs[0]?.grid.rows).toHaveLength(1);
    expect(more.tabs[0]?.pageable).toBe(true);
    const done = withPage(more, "p", { columns: [], rows: [row], hasMore: false, durationMs: 1, error: null });
    expect(done.tabs[0]?.grid.rows).toHaveLength(2);
    expect(done.tabs[0]?.pageable).toBe(false);
    expect(withoutCursor(more, "p").tabs[0]?.pageable).toBe(false);
  });
});
