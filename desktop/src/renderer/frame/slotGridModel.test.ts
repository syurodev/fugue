import { describe, expect, it } from "vitest";
import type { NewPaneInput } from "../slot";
import {
  canDragSlot,
  canDropSlot,
  canMoveSlot,
  computeSlotDropTarget,
  createInitialSlotGrid,
  detectPreset,
  findSlotPosition,
  listSlots,
  memoryOpenAction,
  type SlotRect,
  slotGridReducer,
} from "./slotGridModel";

const SESSION_A: NewPaneInput = {
  kind: "session",
  title: "Claude · Frame",
  subtitle: "fugue-harness",
  sessionId: "sess-a",
  workspaceId: "ws-1",
};

const INBOX_PANE: NewPaneInput = {
  kind: "inbox",
  title: "Approvals Inbox",
};

const TASKS_PANE: NewPaneInput = {
  kind: "tasks",
  title: "Workitems",
};

const ACCOUNTS_PANE: NewPaneInput = {
  kind: "accounts",
  title: "Accounts",
};

describe("slotGridModel", () => {
  it("builds 1-up, 2-up, and 2x2 presets cleanly", () => {
    const one = createInitialSlotGrid("1-up", [SESSION_A]);
    expect(detectPreset(one)).toBe("1-up");
    expect(listSlots(one)).toHaveLength(1);
    expect(one.activeSlotId).toBe("slot-1");

    const two = createInitialSlotGrid("2-up", [SESSION_A, INBOX_PANE]);
    expect(detectPreset(two)).toBe("2-up");
    expect(listSlots(two)).toHaveLength(2);
    expect(two.columns[0]?.slots[0]?.kind).toBe("session");
    expect(two.columns[1]?.slots[0]?.kind).toBe("inbox");

    const quad = createInitialSlotGrid("2x2", [SESSION_A, INBOX_PANE, TASKS_PANE, ACCOUNTS_PANE]);
    expect(detectPreset(quad)).toBe("2x2");
    expect(listSlots(quad)).toHaveLength(4);
    expect(quad.columns[0]?.slots).toHaveLength(2);
    expect(quad.columns[1]?.slots).toHaveLength(2);
  });

  it("supports splitting right and down, focusing by id or index, and maximizing/restoring", () => {
    let state = createInitialSlotGrid("1-up", [SESSION_A]);
    state = slotGridReducer(state, { type: "split_slot", slotId: "slot-1", direction: "right", pane: INBOX_PANE });
    expect(detectPreset(state)).toBe("2-up");
    expect(state.activeSlotId).toBe("slot-2");

    state = slotGridReducer(state, { type: "split_slot", slotId: "slot-2", direction: "down", pane: TASKS_PANE });
    expect(detectPreset(state)).toBe("custom");
    expect(listSlots(state)).toHaveLength(3);
    expect(state.activeSlotId).toBe("slot-3");

    state = slotGridReducer(state, { type: "focus_index", index: 0 });
    expect(state.activeSlotId).toBe("slot-1");

    state = slotGridReducer(state, { type: "toggle_maximize", slotId: "slot-2" });
    expect(state.maximizedSlotId).toBe("slot-2");
    expect(state.activeSlotId).toBe("slot-2");

    state = slotGridReducer(state, { type: "toggle_maximize", slotId: "slot-2" });
    expect(state.maximizedSlotId).toBeNull();
  });

  it("protects main slot (0,0) from direct moves while allowing swaps and make_main", () => {
    let state = createInitialSlotGrid("2x2", [SESSION_A, INBOX_PANE, TASKS_PANE, ACCOUNTS_PANE]);

    // Main slot (0,0) cannot move directly.
    expect(canMoveSlot(state, "slot-1", "right")).toBe(false);
    expect(canMoveSlot(state, "slot-1", "down")).toBe(false);

    // slot-2 at (0,1) cannot move up into main (0,0), but can move right to (1,1).
    expect(canMoveSlot(state, "slot-2", "up")).toBe(false);
    expect(canMoveSlot(state, "slot-2", "right")).toBe(true);

    state = slotGridReducer(state, { type: "move_slot", slotId: "slot-2", direction: "right" });
    expect(findSlotPosition(state, "slot-2")).toMatchObject({ colIndex: 1, rowIndex: 1 });
    expect(findSlotPosition(state, "slot-4")).toMatchObject({ colIndex: 0, rowIndex: 1 });

    // Make main swaps slot-3 (1,0) into (0,0).
    state = slotGridReducer(state, { type: "make_main", slotId: "slot-3" });
    expect(state.columns[0]?.slots[0]?.id).toBe("slot-3");
    expect(state.columns[1]?.slots[0]?.id).toBe("slot-1");
  });

  it("closes slots cleanly and resets the last remaining slot to an empty slot state", () => {
    let state = createInitialSlotGrid("2-up", [SESSION_A, INBOX_PANE]);
    state = slotGridReducer(state, { type: "focus_slot", slotId: "slot-2" });
    state = slotGridReducer(state, { type: "close_slot", slotId: "slot-2" });
    expect(listSlots(state)).toHaveLength(1);
    expect(state.activeSlotId).toBe("slot-1");

    // Closing the final slot replaces it with an empty slot instead of leaving zero panes.
    state = slotGridReducer(state, { type: "close_slot", slotId: "slot-1" });
    expect(listSlots(state)).toHaveLength(1);
    expect(state.columns[0]?.slots[0]?.kind).toBe("empty");
  });

  it("opens or focuses companions and sessions cleanly", () => {
    let state = createInitialSlotGrid("1-up", [SESSION_A]);
    // Opening companion splits right from 1-up.
    state = slotGridReducer(state, { type: "open_companion", pane: INBOX_PANE });
    expect(listSlots(state)).toHaveLength(2);
    expect(state.activeSlotId).toBe("slot-2");

    // Opening an already-open companion focuses it instead of duplicating.
    state = slotGridReducer(state, { type: "focus_index", index: 0 });
    state = slotGridReducer(state, { type: "open_companion", pane: INBOX_PANE });
    expect(listSlots(state)).toHaveLength(2);
    expect(state.activeSlotId).toBe("slot-2");

    // Opening an already-open session focuses its existing slot.
    state = slotGridReducer(state, { type: "open_in_slot", pane: SESSION_A, targetSlotId: "slot-2" });
    expect(state.activeSlotId).toBe("slot-1");
  });

  it("opens the File slot beside the session once, and adds later files as tabs of that slot (FUG-261)", () => {
    const file = (path: string, sessionId = "sess-a"): NewPaneInput => ({ kind: "file", title: "File", sessionId, files: [{ path }], activeFile: path });
    let state = createInitialSlotGrid("1-up", [SESSION_A]);
    state = slotGridReducer(state, { type: "open_beside", slotId: "slot-1", pane: file("a.go") });
    expect(listSlots(state).map((p) => p.pane.kind)).toEqual(["session", "file"]);
    expect(state.activeSlotId).toBe("slot-2");

    // A second file, and the same file again, land in the one File slot.
    state = slotGridReducer(state, { type: "focus_slot", slotId: "slot-1" });
    state = slotGridReducer(state, { type: "open_beside", slotId: "slot-1", pane: file("b.go") });
    state = slotGridReducer(state, { type: "open_beside", slotId: "slot-1", pane: file("a.go") });
    const slots = listSlots(state);
    expect(slots).toHaveLength(2);
    const pane = slots[1]?.pane;
    expect(pane?.files?.map((f) => f.path)).toEqual(["a.go", "b.go"]);
    expect(pane?.activeFile).toBe("a.go");
    expect(state.activeSlotId).toBe("slot-2");

    // Another session gets its own File slot.
    state = slotGridReducer(state, { type: "open_beside", slotId: "slot-1", pane: file("c.go", "sess-b") });
    expect(listSlots(state).filter((p) => p.pane.kind === "file")).toHaveLength(2);
  });

  it("joins the new .sql files of one workspace and root in one File slot, and gives another root its own (FUG-293)", () => {
    const sql = (path: string, rootName = "main", workspaceId = "ws-1"): NewPaneInput => ({
      kind: "file",
      title: "File",
      workspaceId,
      rootName,
      files: [{ path, sql: { connectionId: "db-1", schema: "" } }],
      activeFile: path,
    });
    let state = createInitialSlotGrid("1-up", [INBOX_PANE]);
    state = slotGridReducer(state, { type: "open_beside", slotId: "slot-1", pane: sql("queries/a-1.sql") });
    state = slotGridReducer(state, { type: "open_beside", slotId: "slot-1", pane: sql("queries/a-2.sql") });
    let files = listSlots(state).filter((p) => p.pane.kind === "file");
    expect(files).toHaveLength(1);
    expect(files[0]?.pane.files?.map((f) => f.path)).toEqual(["queries/a-1.sql", "queries/a-2.sql"]);
    expect(files[0]?.pane.files?.[1]?.sql).toEqual({ connectionId: "db-1", schema: "" });
    state = slotGridReducer(state, { type: "open_beside", slotId: "slot-1", pane: sql("queries/b-1.sql", "docs") });
    state = slotGridReducer(state, { type: "open_beside", slotId: "slot-1", pane: sql("queries/c-1.sql", "main", "ws-2") });
    files = listSlots(state).filter((p) => p.pane.kind === "file");
    expect(files).toHaveLength(3);
  });

  it("opens a File pane in a spare slot, never over a session, when the grid is full (FUG-261)", () => {
    let state = createInitialSlotGrid("1-up", [SESSION_A]);
    for (let i = 0; i < 6; i++)
      state = slotGridReducer(state, { type: "split_slot", slotId: "slot-1", direction: "right", pane: { ...SESSION_A, sessionId: `s${i}` } });
    const before = listSlots(state).map((p) => p.pane.sessionId);
    const full = slotGridReducer(state, {
      type: "open_beside",
      slotId: "slot-1",
      pane: { kind: "file", title: "File", sessionId: "zzz", files: [{ path: "a.go" }] },
    });
    expect(listSlots(full).map((p) => p.pane.sessionId)).toEqual(before);
  });

  it("enforces drag and drop rules, main-slot protections, non-main swaps, and grid bounds", () => {
    const one = createInitialSlotGrid("1-up", [SESSION_A]);
    expect(canDragSlot(one, "slot-1")).toBe(false);

    let two = createInitialSlotGrid("2-up", [SESSION_A, INBOX_PANE]);
    expect(canDragSlot(two, "slot-1")).toBe(false);
    expect(canDragSlot(two, "slot-2")).toBe(true);

    // Maximized grid disables dragging.
    const maxed = slotGridReducer(two, { type: "toggle_maximize", slotId: "slot-2" });
    expect(canDragSlot(maxed, "slot-2")).toBe(false);

    // Main slot protections: cannot drop left of (0,0), above (0,0), or swap onto (0,0).
    expect(canDropSlot(two, "slot-2", { kind: "column-before", targetSlotId: "slot-1", targetColIndex: 0, targetRowIndex: 0 })).toBe(false);
    expect(canDropSlot(two, "slot-2", { kind: "row-before", targetSlotId: "slot-1", targetColIndex: 0, targetRowIndex: 0 })).toBe(false);
    expect(canDropSlot(two, "slot-2", { kind: "swap", targetSlotId: "slot-1", targetColIndex: 0, targetRowIndex: 0 })).toBe(false);
    const unchanged = slotGridReducer(two, {
      type: "drop_slot",
      sourceSlotId: "slot-2",
      target: { kind: "swap", targetSlotId: "slot-1", targetColIndex: 0, targetRowIndex: 0 },
    });
    expect(unchanged).toBe(two);
    // No-op column move.
    expect(canDropSlot(two, "slot-2", { kind: "column-after", targetSlotId: "slot-1", targetColIndex: 0, targetRowIndex: 0 })).toBe(false);

    // Edge drop below main slot keeps main at (0,0), stacks col-1 into col-0, and collapses empty col-1.
    two = slotGridReducer(two, {
      type: "drop_slot",
      sourceSlotId: "slot-2",
      target: { kind: "row-after", targetSlotId: "slot-1", targetColIndex: 0, targetRowIndex: 0 },
    });
    expect(two.columns).toHaveLength(1);
    expect(two.columns[0]?.slots.map((s) => s.id)).toEqual(["slot-1", "slot-2"]);

    // Dragging bottom slot of col-0 to right edge of main (column-after on col 0) splits back into 2-up.
    two = slotGridReducer(two, {
      type: "drop_slot",
      sourceSlotId: "slot-2",
      target: { kind: "column-after", targetSlotId: "slot-1", targetColIndex: 0, targetRowIndex: 0 },
    });
    expect(detectPreset(two)).toBe("2-up");
    expect(two.columns.map((c) => c.slots.map((s) => s.id))).toEqual([["slot-1"], ["slot-2"]]);

    // Enforce max 3 columns, max 2 rows, and swap between two non-main slots.
    let threeCols = createInitialSlotGrid("2-up", [SESSION_A, INBOX_PANE]);
    threeCols = slotGridReducer(threeCols, { type: "split_slot", slotId: "slot-2", direction: "right", pane: TASKS_PANE });
    threeCols = slotGridReducer(threeCols, { type: "split_slot", slotId: "slot-2", direction: "down", pane: ACCOUNTS_PANE });
    // Columns: [slot-1], [slot-2, slot-4], [slot-3]
    expect(threeCols.columns).toHaveLength(3);
    // Splitting slot-4 out to a 4th column is forbidden.
    expect(canDropSlot(threeCols, "slot-4", { kind: "column-after", targetSlotId: "slot-3", targetColIndex: 2, targetRowIndex: 0 })).toBe(false);
    // Moving single-slot col-2 (slot-3) before col-1 keeps 3 columns and is allowed.
    expect(canDropSlot(threeCols, "slot-3", { kind: "column-before", targetSlotId: "slot-2", targetColIndex: 1, targetRowIndex: 0 })).toBe(true);
    // Dropping into full 2-row col-1 is forbidden.
    expect(canDropSlot(threeCols, "slot-3", { kind: "row-after", targetSlotId: "slot-4", targetColIndex: 1, targetRowIndex: 1 })).toBe(false);
    // Same-column reorder inside col-1 works when order actually changes.
    expect(canDropSlot(threeCols, "slot-4", { kind: "row-before", targetSlotId: "slot-2", targetColIndex: 1, targetRowIndex: 0 })).toBe(true);
    expect(canDropSlot(threeCols, "slot-4", { kind: "row-after", targetSlotId: "slot-2", targetColIndex: 1, targetRowIndex: 0 })).toBe(false);

    // Swapping two non-main slots (slot-3 with slot-2) keeps main at (0,0).
    const swapped = slotGridReducer(threeCols, {
      type: "drop_slot",
      sourceSlotId: "slot-3",
      target: { kind: "swap", targetSlotId: "slot-2", targetColIndex: 1, targetRowIndex: 0 },
    });
    expect(swapped.columns.map((c) => c.slots.map((s) => s.id))).toEqual([["slot-1"], ["slot-3", "slot-4"], ["slot-2"]]);
    expect(swapped.activeSlotId).toBe("slot-3");

    const reordered = slotGridReducer(threeCols, {
      type: "drop_slot",
      sourceSlotId: "slot-3",
      target: { kind: "column-before", targetSlotId: "slot-2", targetColIndex: 1, targetRowIndex: 0 },
    });
    expect(reordered.columns.map((c) => c.slots.map((s) => s.id))).toEqual([["slot-1"], ["slot-3"], ["slot-2", "slot-4"]]);
  });

  it("computes drop targets accurately from pointer coordinates and slot rects", () => {
    const state = createInitialSlotGrid("2-up", [SESSION_A, INBOX_PANE]);
    const rects: SlotRect[] = [
      { slotId: "slot-1", colIndex: 0, rowIndex: 0, left: 0, top: 0, width: 500, height: 600 },
      { slotId: "slot-2", colIndex: 1, rowIndex: 0, left: 504, top: 0, width: 400, height: 600 },
    ];

    // Main slot center, left edge, and top edge do not yield drop indicators -> null.
    expect(computeSlotDropTarget(state, "slot-2", { x: 250, y: 300 }, rects)).toBeNull();
    expect(computeSlotDropTarget(state, "slot-2", { x: 10, y: 300 }, rects)).toBeNull();
    expect(computeSlotDropTarget(state, "slot-2", { x: 250, y: 10 }, rects)).toBeNull();

    // Bottom edge of main slot -> row-after.
    expect(computeSlotDropTarget(state, "slot-2", { x: 250, y: 580 }, rects)).toEqual({
      kind: "row-after",
      targetSlotId: "slot-1",
      targetColIndex: 0,
      targetRowIndex: 0,
    });

    // Self or outside grid -> null.
    expect(computeSlotDropTarget(state, "slot-2", { x: 700, y: 300 }, rects)).toBeNull();
    expect(computeSlotDropTarget(state, "slot-2", { x: 1200, y: 300 }, rects)).toBeNull();

    // Three-column check: dragging slot-3 over main right edge (column-after) and slot-2 center/left edge.
    const threeCols = slotGridReducer(state, { type: "split_slot", slotId: "slot-2", direction: "right", pane: TASKS_PANE });
    const threeRects: SlotRect[] = [
      { slotId: "slot-1", colIndex: 0, rowIndex: 0, left: 0, top: 0, width: 300, height: 600 },
      { slotId: "slot-2", colIndex: 1, rowIndex: 0, left: 304, top: 0, width: 300, height: 600 },
      { slotId: "slot-3", colIndex: 2, rowIndex: 0, left: 608, top: 0, width: 300, height: 600 },
    ];
    expect(computeSlotDropTarget(threeCols, "slot-3", { x: 280, y: 300 }, threeRects)).toEqual({
      kind: "column-after",
      targetSlotId: "slot-1",
      targetColIndex: 0,
      targetRowIndex: 0,
    });
    expect(computeSlotDropTarget(threeCols, "slot-3", { x: 320, y: 300 }, threeRects)).toEqual({
      kind: "column-before",
      targetSlotId: "slot-2",
      targetColIndex: 1,
      targetRowIndex: 0,
    });
    expect(computeSlotDropTarget(threeCols, "slot-3", { x: 450, y: 300 }, threeRects)).toEqual({
      kind: "swap",
      targetSlotId: "slot-2",
      targetColIndex: 1,
      targetRowIndex: 0,
    });
  });
});

describe("memoryOpenAction (FUG-210)", () => {
  const memory = (id: string): NewPaneInput => ({ kind: "memory", title: `Memory · ${id}`, subtitle: id, workspaceId: id });
  const grid = () => createInitialSlotGrid("2-up", [SESSION_A, INBOX_PANE]);

  it("opens a Memory slot beside the main slot when none is open", () => {
    const state = grid();
    const action = memoryOpenAction(state, memory("ws-1"));
    expect(action).toEqual({ type: "open_companion", pane: memory("ws-1") });
  });

  it("focuses the Memory slot of the same workspace instead of opening a second one", () => {
    const opened = slotGridReducer(grid(), memoryOpenAction(grid(), memory("ws-1")));
    const slot = listSlots(opened).find((p) => p.pane.kind === "memory");
    expect(slot).toBeDefined();
    expect(memoryOpenAction(opened, memory("ws-1"))).toEqual({ type: "focus_slot", slotId: slot?.pane.id });
  });

  it("reuses the Memory slot for another workspace, replacing what it showed", () => {
    const opened = slotGridReducer(grid(), memoryOpenAction(grid(), memory("ws-1")));
    const slot = listSlots(opened).find((p) => p.pane.kind === "memory");
    const action = memoryOpenAction(opened, memory("ws-2"));
    expect(action).toEqual({ type: "open_in_slot", pane: memory("ws-2"), targetSlotId: slot?.pane.id });
    const next = slotGridReducer(opened, action);
    expect(
      listSlots(next)
        .filter((p) => p.pane.kind === "memory")
        .map((p) => p.pane.workspaceId),
    ).toEqual(["ws-2"]);
  });

  describe("open_in_slot for a pane that shares its session with an open session slot", () => {
    const SUBAGENTS: NewPaneInput = { kind: "subagents", title: "Subagents", sessionId: "sess-a", workspaceId: "ws-1" };
    const grid = () => createInitialSlotGrid("2-up", [SESSION_A, SUBAGENTS]);

    it("sets the itemId on the subagents slot in place", () => {
      const before = grid();
      const target = listSlots(before).find((p) => p.pane.kind === "subagents")?.pane.id ?? "";
      const sessionBefore = listSlots(before).find((p) => p.pane.kind === "session")?.pane;
      const next = slotGridReducer(before, { type: "open_in_slot", pane: { ...SUBAGENTS, itemId: "run-1" }, targetSlotId: target });
      const slots = listSlots(next);
      const sub = slots.find((p) => p.pane.id === target)?.pane;
      expect(sub?.kind).toBe("subagents");
      expect(sub?.itemId).toBe("run-1");
      expect(slots.find((p) => p.pane.kind === "session")?.pane).toEqual(sessionBefore);
      expect(next.activeSlotId).toBe(target);
    });

    it("clears the itemId on the back action", () => {
      const before = grid();
      const target = listSlots(before).find((p) => p.pane.kind === "subagents")?.pane.id ?? "";
      const open = slotGridReducer(before, { type: "open_in_slot", pane: { ...SUBAGENTS, itemId: "run-1" }, targetSlotId: target });
      const back = slotGridReducer(open, { type: "open_in_slot", pane: { ...SUBAGENTS, itemId: undefined }, targetSlotId: target });
      const sub = listSlots(back).find((p) => p.pane.id === target)?.pane;
      expect(sub?.kind).toBe("subagents");
      expect(sub?.itemId).toBeUndefined();
    });

    it("still only focuses the slot of an already-open session", () => {
      const before = grid();
      const target = listSlots(before).find((p) => p.pane.kind === "subagents")?.pane.id ?? "";
      const next = slotGridReducer(before, { type: "open_in_slot", pane: SESSION_A, targetSlotId: target });
      expect(next.activeSlotId).toBe(listSlots(before).find((p) => p.pane.kind === "session")?.pane.id);
      expect(next.columns).toEqual(before.columns);
    });
  });
});
