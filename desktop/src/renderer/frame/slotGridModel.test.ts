import { describe, expect, it } from "vitest";
import {
  canMoveSlot,
  createInitialSlotGrid,
  detectPreset,
  findSlotPosition,
  listSlots,
  type NewPaneInput,
  slotGridReducer,
  slotKindLabel,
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
    expect(slotKindLabel("empty")).toBe("Empty");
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
});
