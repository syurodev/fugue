import { describe, expect, it } from "vitest";
import { buildSessionList, CLOSED_PAGE_SIZE, EMPTY_SIDEBAR_PREFS, markSeen, type SidebarPrefs, sessionStatusLine, toggleFold } from "./sessionListModel";
import type { SessionItem } from "./types";

const NOW = Date.parse("2026-12-07T12:00:00Z");
const ago = (ms: number) => new Date(NOW - ms).toISOString();
const H = 3_600_000;
const D = 24 * H;

const item = (id: string, over: Partial<SessionItem> = {}): SessionItem => ({
  id,
  workspaceId: "ws1",
  title: id,
  vendor: "claude",
  model: "m",
  status: "ready",
  updatedAt: ago(2 * H),
  ...over,
});

const closed = (id: string, over: Partial<SessionItem> = {}) => item(id, { closed: true, updatedAt: ago(3 * D), ...over });

const build = (sessions: SessionItem[], over: Partial<Parameters<typeof buildSessionList>[0]> = {}) =>
  buildSessionList({ sessions, filtering: false, pinnedIds: new Set(), seenIds: new Set(), expanded: false, pages: 1, ...over });

const ids = (list: readonly SessionItem[]) => list.map((s) => s.id);

describe("status line", () => {
  it("reads ready with its idle age, and never stacks ready and closed", () => {
    expect(sessionStatusLine(item("a"), NOW)).toBe("ready · 2h");
    expect(sessionStatusLine(closed("a"), NOW)).toBe("closed · 3d");
    expect(sessionStatusLine(closed("a", { status: "ready", statusDetail: "closed" }), NOW)).not.toContain("ready");
  });

  it("keeps the state of a live session without an age", () => {
    expect(sessionStatusLine(item("a", { status: "running" }), NOW)).toBe("running");
    expect(sessionStatusLine(item("a", { status: "needs_approval", statusDetail: "2 requests" }), NOW)).toBe("needs you · 2 requests");
    expect(sessionStatusLine(item("a", { status: "ready", statusDetail: "detached" }), NOW)).toBe("ready · detached");
  });

  it("drops the age when the host sent no usable time", () => {
    expect(sessionStatusLine(item("a", { updatedAt: "" }), NOW)).toBe("ready");
    expect(sessionStatusLine(closed("a", { updatedAt: "" }), NOW)).toBe("closed");
  });
});

describe("the fold", () => {
  const many = [item("o1"), item("o2", { status: "running" }), item("o3"), ...Array.from({ length: 25 }, (_, i) => closed(`c${i}`))];

  it("shows 3 open rows and a Closed · 25 fold, collapsed", () => {
    const list = build(many);
    expect(ids(list.open)).toEqual(["o1", "o2", "o3"]);
    expect(list.closed).toEqual([]);
    expect(list).toMatchObject({ closedCount: 25, hasFold: true, remaining: 0 });
  });

  it("expands to the newest 10 and pages in 10 at a time", () => {
    const first = build(many, { expanded: true });
    expect(ids(first.closed)).toEqual(Array.from({ length: CLOSED_PAGE_SIZE }, (_, i) => `c${i}`));
    expect(first.remaining).toBe(15);
    const second = build(many, { expanded: true, pages: 2 });
    expect(second.closed).toHaveLength(20);
    const third = build(many, { expanded: true, pages: 3 });
    expect([third.closed.length, third.remaining]).toEqual([25, 0]);
  });

  it("has no fold when nothing is closed", () => {
    expect(build([item("a")]).hasFold).toBe(false);
  });

  it("keeps a closed session that failed until it was opened once", () => {
    const failed = closed("f", { closedByError: true });
    expect(ids(build([failed, closed("q")]).open)).toEqual(["f"]);
    const afterOpen = build([failed, closed("q")], { seenIds: new Set(["f"]) });
    expect(ids(afterOpen.open)).toEqual([]);
    expect(afterOpen.closedCount).toBe(2);
  });

  it("keeps the selected or slotted closed session in the open part", () => {
    const list = build([closed("a"), closed("b")], { pinnedIds: new Set(["b"]) });
    expect(ids(list.open)).toEqual(["b"]);
    expect(list.closedCount).toBe(1);
  });

  it("lists every match, closed ones included in order, while a filter is typed", () => {
    const list = build(many, { filtering: true });
    expect(list.open).toHaveLength(28);
    expect(list.hasFold).toBe(false);
  });
});

describe("remembered sidebar state", () => {
  it("toggles a workspace's fold", () => {
    const open = toggleFold(EMPTY_SIDEBAR_PREFS, "ws1");
    expect(open.foldOpen).toEqual(["ws1"]);
    expect(toggleFold(open, "ws1").foldOpen).toEqual([]);
  });

  it("records an opened session once and returns the same value when nothing is new", () => {
    const prefs: SidebarPrefs = markSeen(EMPTY_SIDEBAR_PREFS, ["a", "a", "b"]);
    expect(prefs.seen).toEqual(["a", "b"]);
    expect(markSeen(prefs, ["b"])).toBe(prefs);
  });

  it("keeps the newest 200 opened sessions", () => {
    const prefs = markSeen(
      EMPTY_SIDEBAR_PREFS,
      Array.from({ length: 205 }, (_, i) => `s${i}`),
    );
    expect(prefs.seen).toHaveLength(200);
    expect(prefs.seen[0]).toBe("s5");
  });
});
