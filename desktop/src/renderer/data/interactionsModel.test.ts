import { describe, expect, it } from "vitest";
import { applyRequested, applyResolved, applySnapshot, EMPTY_INTERACTIONS, removeRequest } from "./interactionsModel";
import type { PendingInteractionVM } from "./types";

function req(requestId: string, incarnation = "inc-A"): PendingInteractionVM {
  return {
    requestId,
    incarnation,
    sessionId: "s1",
    tool: "bash",
    kind: "confirm",
    risk: "",
    envTag: "",
    summary: "",
    detail: "",
    body: "",
    offeredOutcomes: [],
    options: [],
    grantScopeLabel: "",
    questions: [],
  };
}

const ids = (s: { items: readonly PendingInteractionVM[] }) => s.items.map((r) => r.requestId);

describe("interactions model", () => {
  it("replaces its state with a snapshot instead of merging", () => {
    let state = applySnapshot(EMPTY_INTERACTIONS, "inc-A", 5, [req("a"), req("b")]);
    state = applySnapshot(state, "inc-A", 6, [req("c")]);
    expect(ids(state)).toEqual(["c"]);
  });

  it("adds a requested event and removes a resolved one, in arrival order", () => {
    let state = applySnapshot(EMPTY_INTERACTIONS, "inc-A", 5, [req("a")]);
    state = applyRequested(state, 6, req("b"));
    state = applyRequested(state, 7, req("c"));
    state = applyResolved(state, 8, "b");
    expect(ids(state)).toEqual(["a", "c"]);
    expect(state.sequence).toBe(8);
  });

  it("drops an event at or below the applied sequence", () => {
    let state = applySnapshot(EMPTY_INTERACTIONS, "inc-A", 5, [req("a")]);
    state = applyRequested(state, 5, req("b"));
    state = applyResolved(state, 4, "a");
    expect(ids(state)).toEqual(["a"]);
  });

  it("ignores a snapshot older than the state", () => {
    const state = applySnapshot(EMPTY_INTERACTIONS, "inc-A", 9, [req("a")]);
    expect(applySnapshot(state, "inc-A", 8, [])).toBe(state);
  });

  it("drops the old state for a snapshot of another incarnation", () => {
    const state = applySnapshot(EMPTY_INTERACTIONS, "inc-A", 90, [req("a")]);
    const next = applySnapshot(state, "inc-B", 1, [req("x", "inc-B"), req("stale", "inc-A")]);
    expect(ids(next)).toEqual(["x"]);
    expect(next.incarnation).toBe("inc-B");
  });

  it("takes the incarnation from the first request when a read names none", () => {
    const state = applySnapshot(EMPTY_INTERACTIONS, "", 3, [req("a", "inc-Z")]);
    expect(state.incarnation).toBe("inc-Z");
  });

  it("ignores a requested event of another incarnation and an unpinned request", () => {
    const state = applySnapshot(EMPTY_INTERACTIONS, "inc-A", 1, []);
    expect(ids(applyRequested(state, 2, req("x", "inc-B")))).toEqual([]);
    expect(ids(applyRequested(state, 2, req("")))).toEqual([]);
  });

  it("updates a request announced twice instead of listing it twice", () => {
    let state = applySnapshot(EMPTY_INTERACTIONS, "inc-A", 1, []);
    state = applyRequested(state, 2, req("a"));
    state = applyRequested(state, 3, { ...req("a"), summary: "changed" });
    expect(state.items).toHaveLength(1);
    expect(state.items[0]?.summary).toBe("changed");
  });

  it("removes an answered request and leaves the state alone for an unknown one", () => {
    const state = applySnapshot(EMPTY_INTERACTIONS, "inc-A", 1, [req("a")]);
    expect(removeRequest(state, "nope")).toBe(state);
    expect(ids(removeRequest(state, "a"))).toEqual([]);
  });
});
