import { describe, expect, it } from "vitest";
import {
  applyDelta,
  applyItemEvent,
  applyPage,
  applyPageFailure,
  applySnapshot,
  applyStateEvent,
  dropState,
  EMPTY_TRANSCRIPT,
  LIVE_IDS_KEPT,
  mergeItems,
  type TranscriptSessionState,
} from "./transcriptModel";
import type { TranscriptItemVM, TranscriptMetaVM, TranscriptViewVM } from "./types";

const view = (text = ""): TranscriptViewVM => ({ text, truncated: false, cutAt: 0, omittedBytes: 0, title: "", input: "", steps: [], files: [] });
const meta = {} as TranscriptMetaVM;

function item(sequence: number, revision = 1, extra: Partial<TranscriptItemVM> = {}): TranscriptItemVM {
  return {
    id: `item-${sequence}`,
    turnId: "t",
    kind: "assistant_message",
    sequence,
    revision,
    createdAt: "",
    updatedAt: "",
    metadata: meta,
    view: view(`r${revision}`),
    contentLocked: false,
    turnOrigin: "",
    ...extra,
  };
}

const ids = (state: { items: readonly TranscriptItemVM[] }) => state.items.map((i) => i.id);

describe("mergeItems", () => {
  it("sorts by sequence whatever the arrival order", () => {
    const merged = mergeItems(mergeItems([], [item(5), item(2)]), [item(9), item(3)]);
    expect(merged.map((i) => i.sequence)).toEqual([2, 3, 5, 9]);
  });

  it("keeps one entry per item id and lets the higher revision win", () => {
    const held = mergeItems([], [item(4, 2)]);
    expect(mergeItems(held, [item(4, 3)])[0]?.revision).toBe(3);
    expect(mergeItems(held, [item(4, 1)])).toBe(held);
    expect(mergeItems(held, [item(4, 2)])).toBe(held);
  });

  it("takes the same revision once the vault unlocked", () => {
    const locked = mergeItems([], [item(4, 1, { contentLocked: true, view: view("") })]);
    const unlocked = mergeItems(locked, [item(4, 1, { view: view("full") })]);
    expect(unlocked[0]?.view.text).toBe("full");
  });

  it("ends the streaming view when a newer revision arrives", () => {
    const held = mergeItems([], [item(4, 1, { streaming: view("partial") })]);
    expect(mergeItems(held, [item(4, 2)])[0]?.streaming).toBeUndefined();
  });

  it("returns the held list itself when nothing changed", () => {
    const held = mergeItems([], [item(1), item(2)]);
    expect(mergeItems(held, [])).toBe(held);
    expect(mergeItems(held, [item(1), item(2)])).toBe(held);
  });
});

describe("topic events", () => {
  const snapshot = (sequence: number, open: TranscriptItemVM[] = []) =>
    applySnapshot(EMPTY_TRANSCRIPT, { sequence, sessionState: "running", contentLocked: false, items: open });

  it("drops a replayed or older event and applies a newer one", () => {
    let state = snapshot(10);
    state = applyItemEvent(state, 11, item(11));
    state = applyItemEvent(state, 11, item(11, 5));
    state = applyItemEvent(state, 9, item(9));
    expect(ids(state)).toEqual(["item-11"]);
    expect(state.items[0]?.revision).toBe(1);
    expect(state.lastSequence).toBe(11);
  });

  it("stamps a live item with its arrival time and keeps its start across updates (FUG-224)", () => {
    let state = snapshot(10);
    state = applyItemEvent(state, 11, item(11), "2026-12-08T02:34:12.038Z");
    state = applyItemEvent(state, 12, item(11, 2), "2026-12-08T02:34:12.956Z");
    expect(state.items[0]).toMatchObject({ createdAt: "2026-12-08T02:34:12.038Z", updatedAt: "2026-12-08T02:34:12.956Z" });
  });

  it("keeps the host's times when the event carries them", () => {
    const stored = { ...item(11), createdAt: "2026-12-08T02:00:00Z", updatedAt: "2026-12-08T02:00:01Z" };
    const state = applyItemEvent(snapshot(10), 11, stored, "2026-12-08T03:00:00Z");
    expect(state.items[0]).toMatchObject({ createdAt: "2026-12-08T02:00:00Z", updatedAt: "2026-12-08T02:00:01Z" });
  });

  it("applies an item revision update without moving the item", () => {
    let state = snapshot(10, [item(3), item(8)]);
    state = applyItemEvent(state, 11, item(3, 2));
    expect(state.items.map((i) => [i.sequence, i.revision])).toEqual([
      [3, 2],
      [8, 1],
    ]);
  });

  it("records the stop proof of a state event", () => {
    let state = applyStateEvent(snapshot(1), 2, {
      turnId: "t",
      state: "closed",
      waitingReason: "",
      outcome: "",
      failureCode: "",
      stopProof: "unproved",
      turnOrigin: "",
    });
    expect(state.stopUnproved).toBe(true);
    state = applyStateEvent(state, 3, { turnId: "t", state: "closed", waitingReason: "", outcome: "", failureCode: "", stopProof: "proved", turnOrigin: "" });
    expect(state.stopUnproved).toBe(false);
  });

  it("shows a delta until a newer durable revision replaces it, and ignores a stale delta", () => {
    let state = snapshot(1, [item(2, 3)]);
    state = applyDelta(state, 1, { itemId: "item-2", baseRevision: 3, kind: "unspecified", view: view("streaming") });
    expect(state.items[0]?.streaming?.text).toBe("streaming");
    const stale = applyDelta(state, 2, { itemId: "item-2", baseRevision: 2, kind: "unspecified", view: view("old") });
    expect(stale.items[0]?.streaming?.text).toBe("streaming");
    state = applyItemEvent(state, 5, item(2, 4));
    expect(state.items[0]?.streaming).toBeUndefined();
  });

  it("keeps the durable title, input and steps a delta leaves empty", () => {
    const base = item(2, 1, { view: { ...view("x"), title: "ls", input: "-la", steps: ["a"] } });
    const state = applyDelta(snapshot(1, [base]), 1, { itemId: "item-2", baseRevision: 1, kind: "unspecified", view: view("out") });
    expect(state.items[0]?.streaming).toMatchObject({ text: "out", title: "ls", input: "-la", steps: ["a"] });
  });
});

describe("provisional streaming deltas (FUG-165)", () => {
  const snapshot = (sequence: number, open: TranscriptItemVM[] = [], sessionState = "running") =>
    applySnapshot(EMPTY_TRANSCRIPT, { sequence, sessionState, contentLocked: false, items: open });

  it("creates a provisional assistant_message at the end when a text delta arrives before the item is stored", () => {
    let state = snapshot(5, [item(1, 1, { kind: "user_message", turnId: "turn-user", turnOrigin: "fugue", view: view("hi") })]);
    state = applyDelta(state, 1, { itemId: "msg-1", baseRevision: 0, kind: "unspecified", view: view("Hello") });
    expect(state.items).toHaveLength(2);
    expect(state.items[1]).toMatchObject({
      id: "msg-1",
      kind: "assistant_message",
      turnId: "turn-user",
      turnOrigin: "fugue",
      provisional: true,
      revision: 0,
      streaming: { text: "Hello" },
    });
  });

  it("prefers the running turn from snapshot or state event and infers supported non-text kinds", () => {
    let state = applySnapshot(EMPTY_TRANSCRIPT, {
      sequence: 5,
      sessionState: "running",
      contentLocked: false,
      turns: [{ turnId: "turn-running", turnOrigin: "vendor", outcome: "", state: "running" }],
      items: [item(1, 1, { kind: "user_message", turnId: "turn-old", turnOrigin: "fugue" })],
    });
    state = applyDelta(state, 1, { itemId: "p-plan", baseRevision: 0, kind: "unspecified", view: { ...view(), steps: ["step 1"] } });
    state = applyDelta(state, 2, {
      itemId: "p-diff",
      baseRevision: 0,
      kind: "unspecified",
      view: { ...view(), files: [{ header: "a.ts", added: 1, removed: 0 }] },
    });
    state = applyDelta(state, 3, { itemId: "p-tool", baseRevision: 0, kind: "unspecified", view: { ...view(), input: "{}" } });
    // Empty or ambiguous title-only views are ignored without creating a provisional item.
    state = applyDelta(state, 4, { itemId: "p-empty", baseRevision: 0, kind: "unspecified", view: view("") });
    state = applyDelta(state, 5, { itemId: "p-ambig", baseRevision: 0, kind: "unspecified", view: { ...view("x"), title: "ambiguous" } });
    expect(state.items.map((i) => [i.id, i.kind, i.turnId, i.provisional])).toEqual([
      ["item-1", "user_message", "turn-old", undefined],
      ["p-plan", "plan", "turn-running", true],
      ["p-diff", "file_change", "turn-running", true],
      ["p-tool", "tool_call", "turn-running", true],
    ]);
  });

  it("applies ordered deltas in place without changing earlier item references, and drops stale deltas", () => {
    const existing = item(1, 1, { kind: "user_message", turnId: "t1" });
    let state = snapshot(1, [existing]);
    state = applyDelta(state, 10, { itemId: "msg-1", baseRevision: 1, kind: "unspecified", view: view("one") });
    const afterFirst = state.items[0];
    state = applyDelta(state, 11, { itemId: "msg-1", baseRevision: 1, kind: "unspecified", view: view("one two") });
    expect(state.items[0]).toBe(afterFirst);
    expect(state.items[1]?.streaming?.text).toBe("one two");

    // Older sequence and older baseRevision are ignored.
    const olderSeq = applyDelta(state, 9, { itemId: "msg-1", baseRevision: 1, kind: "unspecified", view: view("stale seq") });
    expect(olderSeq).toBe(state);
    const olderRev = applyDelta(state, 12, { itemId: "msg-1", baseRevision: 0, kind: "unspecified", view: view("stale rev") });
    expect(olderRev.items[1]?.streaming?.text).toBe("one two");
    expect(olderRev.lastDeltaSequence).toBe(12);
  });

  it("replaces the provisional item when the stored item arrives by event or page without duplicating", () => {
    let state = snapshot(1, [item(1, 1, { kind: "user_message", turnId: "t1" })]);
    state = applyDelta(state, 1, { itemId: "msg-2", baseRevision: 1, kind: "unspecified", view: view("partial") });
    expect(ids(state)).toEqual(["item-1", "msg-2"]);

    state = applyItemEvent(state, 2, item(2, 1, { id: "msg-2", turnId: "t1", view: view("final") }));
    expect(ids(state)).toEqual(["item-1", "msg-2"]);
    expect(state.items[1]).toMatchObject({ id: "msg-2", revision: 1, view: { text: "final" } });
    expect(state.items[1]?.provisional).toBeUndefined();
    expect(state.items[1]?.streaming).toBeUndefined();

    // Also when the stored item arrives via a page read instead of a topic event.
    let pageState = snapshot(1, [item(1, 1, { kind: "user_message", turnId: "t1" })]);
    pageState = applyDelta(pageState, 1, { itemId: "msg-3", baseRevision: 0, kind: "unspecified", view: view("draft") });
    pageState = applyPage(pageState, pageState.generation, "newest", {
      items: [item(1, 1, { kind: "user_message", turnId: "t1" }), item(3, 1, { id: "msg-3", turnId: "t1", view: view("stored") })],
      hasMore: false,
    });
    expect(ids(pageState)).toEqual(["item-1", "msg-3"]);
    expect(pageState.items[1]?.provisional).toBeUndefined();
    expect(pageState.items[1]?.streaming).toBeUndefined();
  });

  it("replaces accumulated deltas by the recorded item with the same id and leaves nothing behind (FUG-174)", () => {
    let state = snapshot(1, [item(1, 1, { kind: "user_message", turnId: "t1" })]);
    // The adapter streams the accumulated text under the id the item is recorded with.
    state = applyDelta(state, 1, { itemId: "msg_x-text-1", baseRevision: 0, kind: "unspecified", view: view("Hel") });
    state = applyDelta(state, 2, { itemId: "msg_x-text-1", baseRevision: 0, kind: "unspecified", view: view("Hello, world") });
    expect(ids(state)).toEqual(["item-1", "msg_x-text-1"]);
    expect(state.items[1]?.streaming?.text).toBe("Hello, world");

    state = applyItemEvent(state, 2, item(2, 0, { id: "msg_x-text-1", kind: "assistant_message", turnId: "t1", view: view("Hello, world") }));
    expect(ids(state)).toEqual(["item-1", "msg_x-text-1"]);
    expect(state.items.filter((i) => i.provisional)).toEqual([]);
    expect(state.items[1]?.streaming).toBeUndefined();
    expect(state.items[1]?.view.text).toBe("Hello, world");
    expect(state.provisionalRevisions).toEqual({});
  });

  it("removes provisional items when the turn ends, fails, is interrupted, or the session closes", () => {
    const startTurn = () => {
      let s = snapshot(1, [item(1, 1, { kind: "user_message", turnId: "t1" })]);
      s = applyStateEvent(s, 2, { turnId: "t1", state: "running", waitingReason: "", outcome: "", failureCode: "", stopProof: "", turnOrigin: "fugue" });
      return applyDelta(s, 1, { itemId: "msg-tmp", baseRevision: 0, kind: "unspecified", view: view("halfway") });
    };

    const interrupted = applyStateEvent(startTurn(), 3, {
      turnId: "t1",
      state: "ready",
      waitingReason: "",
      outcome: "interrupted",
      failureCode: "",
      stopProof: "",
      turnOrigin: "fugue",
    });
    expect(ids(interrupted)).toEqual(["item-1"]);

    const failed = applyStateEvent(startTurn(), 3, {
      turnId: "t1",
      state: "ready",
      waitingReason: "",
      outcome: "failed",
      failureCode: "vendor_failure",
      stopProof: "",
      turnOrigin: "fugue",
    });
    expect(ids(failed)).toEqual(["item-1"]);

    const endedEmpty = applyStateEvent(startTurn(), 3, {
      turnId: "t1",
      state: "ready",
      waitingReason: "",
      outcome: "completed",
      failureCode: "",
      stopProof: "",
      turnOrigin: "fugue",
    });
    expect(ids(endedEmpty)).toEqual(["item-1"]);

    const closed = applyStateEvent(startTurn(), 3, {
      turnId: "",
      state: "closed",
      waitingReason: "",
      outcome: "",
      failureCode: "",
      stopProof: "proved",
      turnOrigin: "",
    });
    expect(ids(closed)).toEqual(["item-1"]);
  });

  it("leaves no ghost provisional items across snapshot, dropState, or stale page generation", () => {
    let state = snapshot(1, [item(1, 1, { kind: "user_message", turnId: "t1" })]);
    state = applyDelta(state, 1, { itemId: "ghost", baseRevision: 0, kind: "unspecified", view: view("ghost text") });
    expect(ids(state)).toEqual(["item-1", "ghost"]);

    const resynced = applySnapshot(state, { sequence: 10, sessionState: "ready", contentLocked: false, items: [] });
    expect(ids(resynced)).toEqual([]);
    expect(resynced.generation).toBe(state.generation + 1);

    const dropped = dropState(state);
    expect(ids(dropped)).toEqual([]);
    expect(dropped.generation).toBe(state.generation + 1);

    // A page from the old generation cannot resurrect anything.
    expect(applyPage(resynced, state.generation, "newest", { items: [item(1)], hasMore: false })).toBe(resynced);
  });
});

describe("snapshot", () => {
  it("drops everything held instead of merging, and starts a new generation", () => {
    let state: TranscriptSessionState = applySnapshot(EMPTY_TRANSCRIPT, {
      sequence: 5,
      sessionState: "running",
      contentLocked: false,
      items: [item(1), item(2)],
    });
    state = applyPage(state, state.generation, "newest", { items: [item(1), item(2), item(3)], hasMore: true });
    const next = applySnapshot(state, { sequence: 20, sessionState: "idle", contentLocked: false, items: [item(30)] });
    expect(ids(next)).toEqual(["item-30"]);
    expect(next.generation).toBe(state.generation + 1);
    expect(next).toMatchObject({ newestLoaded: false, pageFloor: null, hasMore: false, lastSequence: 20, sessionState: "idle" });
  });

  it("discards a page that was read before the snapshot", () => {
    const first = applySnapshot(EMPTY_TRANSCRIPT, { sequence: 5, sessionState: "", contentLocked: false, items: [] });
    const second = applySnapshot(first, { sequence: 9, sessionState: "", contentLocked: false, items: [] });
    expect(applyPage(second, first.generation, "newest", { items: [item(1)], hasMore: false })).toBe(second);
    expect(applyPageFailure(second, first.generation, "newest", "boom")).toBe(second);
  });

  it("marks the snapshot items with the content-locked state", () => {
    const state = applySnapshot(EMPTY_TRANSCRIPT, { sequence: 1, sessionState: "", contentLocked: true, items: [item(1)] });
    expect(state.items[0]?.contentLocked).toBe(true);
  });
});

describe("pages", () => {
  const loaded = (items: TranscriptItemVM[], hasMore: boolean) => {
    const base = applySnapshot(EMPTY_TRANSCRIPT, { sequence: 1, sessionState: "", contentLocked: false, items: [] });
    return applyPage(base, base.generation, "newest", { items, hasMore });
  };

  it("takes the page cursor from the pages, never from live items", () => {
    let state = loaded([item(101), item(102)], true);
    state = applyItemEvent(state, 50, item(3));
    expect(state.pageFloor).toBe(101);
    state = applyPage(state, state.generation, "older", { items: [item(51), item(52)], hasMore: true });
    expect(state.pageFloor).toBe(51);
  });

  it("stops paging when the host reports no more, or sends an empty page", () => {
    expect(loaded([item(1)], false).hasMore).toBe(false);
    expect(loaded([], true).hasMore).toBe(false);
  });

  it("keeps the live items and the newer revisions when a page lands after them", () => {
    let state = applySnapshot(EMPTY_TRANSCRIPT, { sequence: 1, sessionState: "", contentLocked: false, items: [] });
    state = applyItemEvent(state, 2, item(9, 4));
    state = applyPage(state, state.generation, "newest", { items: [item(7), item(8), item(9, 2)], hasMore: false });
    expect(state.items.map((i) => [i.sequence, i.revision])).toEqual([
      [7, 1],
      [8, 1],
      [9, 4],
    ]);
  });

  it("records a failure and clears it on the next success", () => {
    const base = applySnapshot(EMPTY_TRANSCRIPT, { sequence: 1, sessionState: "", contentLocked: false, items: [] });
    const failed = applyPageFailure({ ...base, loadingNewest: true }, base.generation, "newest", "unavailable");
    expect(failed).toMatchObject({ loadingNewest: false, error: { scope: "newest", message: "unavailable" } });
    expect(applyPage(failed, failed.generation, "newest", { items: [item(1)], hasMore: false }).error).toBeNull();
  });
});

describe("provisional reasoning from the delta kind (FUG-177)", () => {
  const snapshot = (sequence: number, open: TranscriptItemVM[] = []) =>
    applySnapshot(EMPTY_TRANSCRIPT, { sequence, sessionState: "running", contentLocked: false, items: open });
  const user = () => item(1, 1, { kind: "user_message", turnId: "t1" });

  it("creates a provisional item of the kind the delta carries", () => {
    let state = snapshot(1, [user()]);
    state = applyDelta(state, 1, { itemId: "m-1-thinking-1", baseRevision: 0, kind: "reasoning", view: view("weighing options") });
    expect(state.items[1]).toMatchObject({ id: "m-1-thinking-1", kind: "reasoning", provisional: true, streaming: { text: "weighing options" } });
  });

  it("lets the delta kind win over what the view suggests", () => {
    const state = applyDelta(snapshot(1, [user()]), 1, { itemId: "p", baseRevision: 0, kind: "reasoning", view: { ...view("x"), input: "{}" } });
    expect(state.items[1]?.kind).toBe("reasoning");
  });

  it("replaces the provisional reasoning item when the recorded item arrives, with no leftover row", () => {
    let state = snapshot(1, [user()]);
    state = applyDelta(state, 1, { itemId: "m-1-thinking-1", baseRevision: 0, kind: "reasoning", view: view("hm") });
    state = applyDelta(state, 2, { itemId: "m-1-thinking-1", baseRevision: 0, kind: "reasoning", view: view("hmm, ok") });
    expect(state.items.filter((i) => i.provisional)).toHaveLength(1);

    state = applyItemEvent(state, 2, item(2, 1, { id: "m-1-thinking-1", kind: "reasoning", turnId: "t1", view: view("hmm, ok") }));
    expect(ids(state)).toEqual(["item-1", "m-1-thinking-1"]);
    expect(state.items[1]).toMatchObject({ kind: "reasoning", revision: 1 });
    expect(state.items[1]?.provisional).toBeUndefined();
    expect(state.items[1]?.streaming).toBeUndefined();
  });

  it("falls back to inference when the kind is unspecified: text becomes a reply and a bare title is ignored", () => {
    let state = snapshot(1, [user()]);
    state = applyDelta(state, 1, { itemId: "a", baseRevision: 0, kind: "unspecified", view: view("reply") });
    state = applyDelta(state, 2, { itemId: "b", baseRevision: 0, kind: "unspecified", view: { ...view("x"), title: "t" } });
    expect(state.items.map((i) => [i.id, i.kind])).toEqual([
      ["item-1", "user_message"],
      ["a", "assistant_message"],
    ]);
  });
});

describe("live ids (FUG-180)", () => {
  const snapshot = (sequence: number, open: TranscriptItemVM[] = []) =>
    applySnapshot(EMPTY_TRANSCRIPT, { sequence, sessionState: "running", contentLocked: false, items: open });

  it("records a new durable item and a delta-created provisional item, once each", () => {
    let state = snapshot(1, [item(1)]);
    state = applyItemEvent(state, 2, item(2));
    state = applyDelta(state, 1, { itemId: "stream", baseRevision: 0, kind: "assistant_message", view: view("a") });
    state = applyDelta(state, 2, { itemId: "stream", baseRevision: 0, kind: "assistant_message", view: view("ab") });
    expect(state.liveIds).toEqual(["item-2", "stream"]);
  });

  it("does not record a provisional item that becomes durable, or a revision change", () => {
    let state = snapshot(1, [item(1)]);
    state = applyDelta(state, 1, { itemId: "stream", baseRevision: 0, kind: "assistant_message", view: view("a") });
    state = applyItemEvent(state, 2, item(2, 1, { id: "stream" }));
    state = applyItemEvent(state, 3, item(2, 2, { id: "stream" }));
    expect(state.liveIds).toEqual(["stream"]);
  });

  it("never records snapshot items or pages, and starts empty after a reset", () => {
    let state = snapshot(1, [item(1), item(2)]);
    expect(state.liveIds).toEqual([]);
    state = applyPage(state, state.generation, "newest", { items: [item(3)], hasMore: true });
    state = applyPage(state, state.generation, "older", { items: [item(0)], hasMore: false });
    expect(state.liveIds).toEqual([]);
    state = applyItemEvent(state, 5, item(5));
    expect(state.liveIds).toEqual(["item-5"]);
    expect(dropState(state).liveIds).toEqual([]);
    expect(applySnapshot(state, { items: [], sequence: 9, sessionState: "ready", contentLocked: false }).liveIds).toEqual([]);
  });

  it("keeps only the newest ids", () => {
    let state = snapshot(1);
    for (let i = 2; i < LIVE_IDS_KEPT + 20; i++) state = applyItemEvent(state, i, item(i));
    state = applyDelta(state, 1, { itemId: "stream", baseRevision: 0, kind: "assistant_message", view: view("a") });
    expect(state.liveIds).toHaveLength(LIVE_IDS_KEPT);
    expect(state.liveIds.at(-1)).toBe("stream");
    expect(state.liveIds.at(-2)).toBe(`item-${LIVE_IDS_KEPT + 19}`);
    expect(state.liveIds).not.toContain("item-2");
  });
});
