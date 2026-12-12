import { describe, expect, it } from "vitest";
import { EMPTY_NAVIGATION, forget, goBack, goForward, MAX_HISTORY, type Place, visit } from "./definitionHistory";

const at = (path: string, line: number, column = 1): Place => ({ path, line, column });

describe("definition history", () => {
  it("goes back to where the user jumped from, then forward again to where they were", () => {
    const jumped = visit(EMPTY_NAVIGATION, at("a.go", 10, 4));
    const back = goBack(jumped, at("b.go", 3));
    expect(back?.to).toEqual(at("a.go", 10, 4));
    const forward = goForward(back?.history ?? EMPTY_NAVIGATION, at("a.go", 10, 4));
    expect(forward?.to).toEqual(at("b.go", 3));
    expect(forward?.history).toEqual({ back: [at("a.go", 10, 4)], forward: [] });
  });

  it("has nowhere to go from an empty history, in either direction", () => {
    expect(goBack(EMPTY_NAVIGATION, at("a.go", 1))).toBeUndefined();
    expect(goForward(EMPTY_NAVIGATION, at("a.go", 1))).toBeUndefined();
  });

  it("forgets Forward when the user jumps somewhere new", () => {
    const back = goBack(visit(EMPTY_NAVIGATION, at("a.go", 1)), at("b.go", 1));
    expect(back?.history.forward).toHaveLength(1);
    expect(visit(back?.history ?? EMPTY_NAVIGATION, at("a.go", 5)).forward).toEqual([]);
  });

  it("remembers at most MAX_HISTORY places, the newest", () => {
    let history = EMPTY_NAVIGATION;
    for (let i = 1; i <= MAX_HISTORY + 5; i++) history = visit(history, at("a.go", i));
    expect(history.back).toHaveLength(MAX_HISTORY);
    expect(history.back.at(-1)?.line).toBe(MAX_HISTORY + 5);
    expect(history.back[0]?.line).toBe(6);
  });

  it("drops the places of tabs that were closed", () => {
    const history = { back: [at("a.go", 1), at("gone.go", 2)], forward: [at("gone.go", 3), at("a.go", 4)] };
    expect(forget(history, new Set(["a.go"]))).toEqual({ back: [at("a.go", 1)], forward: [at("a.go", 4)] });
  });
});
