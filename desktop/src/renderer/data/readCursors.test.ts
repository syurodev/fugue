import { describe, expect, it, vi } from "vitest";
import { createReadCursors } from "./readCursors";

const memory = (initial?: string) => {
  const map = new Map<string, string>(initial === undefined ? [] : [["fugue.team.read.v1", initial]]);
  return { map, getItem: (k: string) => map.get(k) ?? null, setItem: (k: string, v: string) => void map.set(k, v) };
};

describe("read cursors (DA-E13)", () => {
  it("hands back the same snapshot for a team that has none, so a subscribed view does not loop", () => {
    const cursors = createReadCursors(memory());
    expect(cursors.get("t1")).toBe(cursors.get("t1"));
    expect(cursors.get("t1")).toBe(cursors.get("t2"));
  });

  it("keeps each thread's position across a reopen and only moves it forward", () => {
    const storage = memory();
    const first = createReadCursors(storage);
    expect(first.advance("t1", "", 5)).toBe(true);
    expect(first.advance("t1", "t1.api", 9)).toBe(true);
    expect(first.advance("t1", "", 3)).toBe(false);
    expect(first.advance("t1", "", 5)).toBe(false);
    const reopened = createReadCursors(storage);
    expect(reopened.get("t1")).toEqual({ "": 5, "t1.api": 9 });
    expect(reopened.get("t2")).toEqual({});
  });

  it("tells subscribers when a position moves and not when it does not", () => {
    const cursors = createReadCursors(memory());
    const listener = vi.fn();
    const stop = cursors.subscribe(listener);
    cursors.advance("t1", "", 1);
    cursors.advance("t1", "", 1);
    expect(listener).toHaveBeenCalledTimes(1);
    stop();
    cursors.advance("t1", "", 2);
    expect(listener).toHaveBeenCalledTimes(1);
  });

  it("starts empty from a store that is missing, damaged or holds nonsense, and still works when it cannot write", () => {
    expect(createReadCursors(undefined).get("t1")).toEqual({});
    expect(createReadCursors(memory("{not json")).get("t1")).toEqual({});
    expect(createReadCursors(memory("[1,2]")).get("t1")).toEqual({});
    expect(createReadCursors(memory(JSON.stringify({ t1: { a: "x", b: -2, c: 1.5, d: 4 }, t2: 7 }))).get("t1")).toEqual({ d: 4 });
    const failing = {
      getItem: () => null,
      setItem: () => {
        throw new Error("quota");
      },
    };
    const cursors = createReadCursors(failing);
    expect(cursors.advance("t1", "", 2)).toBe(true);
    expect(cursors.get("t1")).toEqual({ "": 2 });
  });

  it("keeps a bounded number of teams, dropping the oldest", () => {
    const cursors = createReadCursors(memory());
    for (let i = 0; i < 70; i++) cursors.advance(`team-${i}`, "", 1);
    expect(cursors.get("team-0")).toEqual({});
    expect(cursors.get("team-69")).toEqual({ "": 1 });
  });
});
