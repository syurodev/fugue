import { mergeFileTabs, type NewPaneInput, type SlotPane, slotHasUnsaved, unsavedOfSlot } from "../slot";
import { findReusableSlot } from "./slotDedupeModel";
import { canDragSlot, canDropSlot, computeSlotDropTarget, dropSlot, type SlotDropKind, type SlotDropTarget, type SlotRect } from "./slotDropModel";
import { cloneColumns, findSlotPosition, listSlots, MAX_GRID_COLUMNS, MAX_ROWS_PER_COLUMN, makeEmptyPane, normalizeColumns } from "./slotGridHelpers";
import { setColumnWeights, setRowWeights } from "./slotResizeModel";
import type { SlotColumn, SlotDirection, SlotGridState, SlotPreset } from "./types";

export {
  canDragSlot,
  canDropSlot,
  computeSlotDropTarget,
  findSlotPosition,
  listSlots,
  MAX_GRID_COLUMNS,
  MAX_ROWS_PER_COLUMN,
  type SlotDropKind,
  type SlotDropTarget,
  type SlotRect,
};

export type SlotGridAction =
  | { readonly type: "focus_slot"; readonly slotId: string }
  | { readonly type: "focus_index"; readonly index: number }
  | { readonly type: "apply_preset"; readonly preset: Exclude<SlotPreset, "custom">; readonly fillWith?: NewPaneInput[] }
  | { readonly type: "split_slot"; readonly slotId: string; readonly direction: "right" | "down"; readonly pane?: NewPaneInput }
  | { readonly type: "toggle_maximize"; readonly slotId: string }
  | { readonly type: "close_slot"; readonly slotId: string }
  | { readonly type: "move_slot"; readonly slotId: string; readonly direction: SlotDirection }
  | { readonly type: "make_main"; readonly slotId: string }
  | { readonly type: "drop_slot"; readonly sourceSlotId: string; readonly target: SlotDropTarget }
  | { readonly type: "open_in_slot"; readonly pane: NewPaneInput; readonly targetSlotId?: string }
  | { readonly type: "open_companion"; readonly pane: NewPaneInput }
  | { readonly type: "open_new_slot"; readonly slotId: string; readonly pane: NewPaneInput }
  | { readonly type: "open_beside"; readonly slotId: string; readonly pane: NewPaneInput }
  | { readonly type: "resize_columns"; readonly index: number; readonly weights: readonly [number, number] }
  | { readonly type: "resize_rows"; readonly colIndex: number; readonly row: number; readonly weights: readonly [number, number] }
  | { readonly type: "open_agent"; readonly pane: NewPaneInput; readonly restoreAndReuse?: boolean };

export function createInitialSlotGrid(preset: Exclude<SlotPreset, "custom"> = "2-up", initialPanes: readonly NewPaneInput[] = []): SlotGridState {
  let seq = 1;
  const nextPane = (idx: number): SlotPane => {
    const id = `slot-${seq++}`;
    const input = initialPanes[idx];
    return input ? { ...input, id } : makeEmptyPane(id);
  };

  if (preset === "1-up") {
    const p0 = nextPane(0);
    return {
      columns: [{ id: "col-0", widthWeight: 1, slots: [p0] }],
      activeSlotId: p0.id,
      maximizedSlotId: null,
      nextIdSeq: seq,
    };
  }

  if (preset === "2-up") {
    const p0 = nextPane(0);
    const p1 = nextPane(1);
    return {
      columns: [
        { id: "col-0", widthWeight: 1.25, slots: [p0] },
        { id: "col-1", widthWeight: 1, slots: [p1] },
      ],
      activeSlotId: p0.id,
      maximizedSlotId: null,
      nextIdSeq: seq,
    };
  }

  const p0 = nextPane(0);
  const p1 = nextPane(1);
  const p2 = nextPane(2);
  const p3 = nextPane(3);
  return {
    columns: [
      { id: "col-0", widthWeight: 1, slots: [p0, p1] },
      { id: "col-1", widthWeight: 1, slots: [p2, p3] },
    ],
    activeSlotId: p0.id,
    maximizedSlotId: null,
    nextIdSeq: seq,
  };
}

export function detectPreset(state: SlotGridState): SlotPreset {
  if (state.columns.length === 1 && state.columns[0]?.slots.length === 1) {
    return "1-up";
  }
  if (state.columns.length === 2 && state.columns[0]?.slots.length === 1 && state.columns[1]?.slots.length === 1) {
    return "2-up";
  }
  if (state.columns.length === 2 && state.columns[0]?.slots.length === 2 && state.columns[1]?.slots.length === 2) {
    return "2x2";
  }
  return "custom";
}

export function canMoveSlot(state: SlotGridState, slotId: string, direction: SlotDirection): boolean {
  const pos = findSlotPosition(state, slotId);
  if (!pos) return false;
  if (pos.colIndex === 0 && pos.rowIndex === 0) return false;

  let targetCol = pos.colIndex;
  let targetRow = pos.rowIndex;
  if (direction === "left") targetCol--;
  else if (direction === "right") targetCol++;
  else if (direction === "up") targetRow--;
  else if (direction === "down") targetRow++;

  if (targetCol === 0 && targetRow === 0) return false;
  const col = state.columns[targetCol];
  if (!col) return false;
  return targetRow >= 0 && targetRow < col.slots.length;
}

function applyPreset(state: SlotGridState, preset: Exclude<SlotPreset, "custom">, fillWith: readonly NewPaneInput[] = []): SlotGridState {
  const existing = listSlots(state).map((p) => p.pane);
  let seq = state.nextIdSeq;
  let fillCursor = 0;

  const takePane = (idx: number): SlotPane => {
    const existingPane = existing[idx];
    if (existingPane) return existingPane;
    const filler = fillWith[fillCursor++];
    const id = `slot-${seq++}`;
    return filler ? { ...filler, id } : makeEmptyPane(id);
  };

  let columns: SlotColumn[];
  if (preset === "1-up") {
    columns = [{ id: "col-0", widthWeight: 1, slots: [takePane(0)] }];
  } else if (preset === "2-up") {
    columns = [
      { id: "col-0", widthWeight: 1.25, slots: [takePane(0)] },
      { id: "col-1", widthWeight: 1, slots: [takePane(1)] },
    ];
  } else {
    columns = [
      { id: "col-0", widthWeight: 1, slots: [takePane(0), takePane(1)] },
      { id: "col-1", widthWeight: 1, slots: [takePane(2), takePane(3)] },
    ];
  }

  const normalized = normalizeColumns(columns, state.activeSlotId, null);
  return {
    ...normalized,
    nextIdSeq: seq,
  };
}

function splitSlot(state: SlotGridState, slotId: string, direction: "right" | "down", pane?: NewPaneInput): SlotGridState {
  const pos = findSlotPosition(state, slotId);
  if (!pos) return state;

  const newId = `slot-${state.nextIdSeq}`;
  const newPane: SlotPane = pane ? { ...pane, id: newId } : makeEmptyPane(newId);
  const cols = cloneColumns(state.columns);

  if (direction === "down") {
    const targetCol = cols[pos.colIndex];
    if (!targetCol || targetCol.slots.length >= MAX_ROWS_PER_COLUMN) {
      return state;
    }
    const nextSlots = [...targetCol.slots];
    nextSlots.splice(pos.rowIndex + 1, 0, newPane);
    cols[pos.colIndex] = { ...targetCol, slots: nextSlots };
  } else {
    if (cols.length < MAX_GRID_COLUMNS) {
      cols.splice(pos.colIndex + 1, 0, {
        id: `col-${cols.length}`,
        widthWeight: 1,
        slots: [newPane],
      });
    } else {
      // Grid already has 3 columns: place in the nearest column with room.
      const openColIndex = cols.findIndex((c) => c.slots.length < MAX_ROWS_PER_COLUMN);
      if (openColIndex === -1) return state;
      const targetCol = cols[openColIndex];
      if (!targetCol) return state;
      cols[openColIndex] = { ...targetCol, slots: [...targetCol.slots, newPane] };
    }
  }

  const normalized = normalizeColumns(cols, newId, null);
  return {
    ...normalized,
    nextIdSeq: state.nextIdSeq + 1,
  };
}

function closeSlot(state: SlotGridState, slotId: string): SlotGridState {
  const positions = listSlots(state);
  const target = positions.find((p) => p.pane.id === slotId);
  if (!target) return state;

  if (positions.length === 1) {
    // Keep the final slot alive as an empty slot state rather than leaving a blank void.
    const emptyPane = makeEmptyPane(target.pane.id);
    return {
      columns: [{ id: "col-0", widthWeight: 1, slots: [emptyPane] }],
      activeSlotId: emptyPane.id,
      maximizedSlotId: null,
      nextIdSeq: state.nextIdSeq,
    };
  }

  const cols = cloneColumns(state.columns);
  const col = cols[target.colIndex];
  if (!col) return state;
  const nextSlots = col.slots.filter((s) => s.id !== slotId);
  cols[target.colIndex] = { ...col, slots: nextSlots };

  const fallbackSlot = positions[Math.max(0, target.flatIndex - 1)]?.pane.id ?? positions[target.flatIndex + 1]?.pane.id ?? "";
  const nextActive = state.activeSlotId === slotId ? fallbackSlot : state.activeSlotId;
  const normalized = normalizeColumns(cols, nextActive, state.maximizedSlotId === slotId ? null : state.maximizedSlotId);
  return {
    ...normalized,
    nextIdSeq: state.nextIdSeq,
  };
}

function moveSlot(state: SlotGridState, slotId: string, direction: SlotDirection): SlotGridState {
  if (!canMoveSlot(state, slotId, direction)) return state;
  const pos = findSlotPosition(state, slotId);
  if (!pos) return state;

  let targetCol = pos.colIndex;
  let targetRow = pos.rowIndex;
  if (direction === "left") targetCol--;
  else if (direction === "right") targetCol++;
  else if (direction === "up") targetRow--;
  else if (direction === "down") targetRow++;

  const cols = cloneColumns(state.columns);
  const srcCol = cols[pos.colIndex];
  const dstCol = cols[targetCol];
  if (!srcCol || !dstCol) return state;

  const srcPane = srcCol.slots[pos.rowIndex];
  const dstPane = dstCol.slots[targetRow];
  if (!srcPane || !dstPane) return state;

  const srcSlots = [...srcCol.slots];
  const dstSlots = targetCol === pos.colIndex ? srcSlots : [...dstCol.slots];
  srcSlots[pos.rowIndex] = dstPane;
  dstSlots[targetRow] = srcPane;

  cols[pos.colIndex] = { ...srcCol, slots: srcSlots };
  if (targetCol !== pos.colIndex) {
    cols[targetCol] = { ...dstCol, slots: dstSlots };
  }

  return {
    ...state,
    columns: cols,
    activeSlotId: slotId,
  };
}

function makeMain(state: SlotGridState, slotId: string): SlotGridState {
  const pos = findSlotPosition(state, slotId);
  const mainPane = state.columns[0]?.slots[0];
  if (!pos || !mainPane || (pos.colIndex === 0 && pos.rowIndex === 0)) return state;

  const cols = cloneColumns(state.columns);
  const col0 = cols[0];
  const targetCol = cols[pos.colIndex];
  if (!col0 || !targetCol) return state;

  const col0Slots = [...col0.slots];
  const targetSlots = pos.colIndex === 0 ? col0Slots : [...targetCol.slots];
  col0Slots[0] = pos.pane;
  targetSlots[pos.rowIndex] = mainPane;

  cols[0] = { ...col0, slots: col0Slots };
  if (pos.colIndex !== 0) {
    cols[pos.colIndex] = { ...targetCol, slots: targetSlots };
  }

  return {
    ...state,
    columns: cols,
    activeSlotId: pos.pane.id,
  };
}

function openInSlot(state: SlotGridState, pane: NewPaneInput, targetSlotId?: string): SlotGridState {
  const positions = listSlots(state);
  // Only a session pane is deduped by its session. A companion pane (Subagents) carries the lead's sessionId too, and must update in place.
  if (pane.kind === "session" && pane.sessionId) {
    const existingSession = positions.find((p) => p.pane.kind === "session" && p.pane.sessionId === pane.sessionId);
    if (existingSession) {
      return {
        ...state,
        activeSlotId: existingSession.pane.id,
      };
    }
  }

  const slotId = targetSlotId ?? state.activeSlotId;
  const targetPos = positions.find((p) => p.pane.id === slotId) ?? positions[0];
  if (!targetPos) return state;

  const cols = cloneColumns(state.columns);
  const col = cols[targetPos.colIndex];
  if (!col) return state;

  const updatedPane: SlotPane = { ...pane, id: targetPos.pane.id };
  const nextSlots = [...col.slots];
  nextSlots[targetPos.rowIndex] = updatedPane;
  cols[targetPos.colIndex] = { ...col, slots: nextSlots };

  return {
    ...state,
    columns: cols,
    activeSlotId: updatedPane.id,
  };
}

function openCompanion(state: SlotGridState, pane: NewPaneInput): SlotGridState {
  const positions = listSlots(state);
  const existing = positions.find((p) => p.pane.kind === pane.kind);
  if (existing) {
    return {
      ...state,
      activeSlotId: existing.pane.id,
      maximizedSlotId: state.maximizedSlotId && state.maximizedSlotId !== existing.pane.id ? null : state.maximizedSlotId,
    };
  }

  const empty = positions.find((p) => p.pane.kind === "empty");
  if (empty) {
    return openInSlot(state, pane, empty.pane.id);
  }

  const mainId = state.columns[0]?.slots[0]?.id;
  if (mainId) {
    const split = splitSlot(state, mainId, "right", pane);
    if (split !== state) return split;
  }

  return openInSlot(state, pane, state.activeSlotId);
}

/** "Open in a new slot" without duplicates (FUG-324): focus or retarget the slot already showing it, else split right. */
function openNewSlot(state: SlotGridState, originId: string, pane: NewPaneInput): SlotGridState {
  const reuse = findReusableSlot(state, pane);
  if (!reuse) return splitSlot(state, originId, "right", pane);
  const base = reuse.mode === "retarget" ? openInSlot(state, pane, reuse.slotId) : state;
  return {
    ...base,
    activeSlotId: reuse.slotId,
    maximizedSlotId: base.maximizedSlotId && base.maximizedSlotId !== reuse.slotId ? null : base.maximizedSlotId,
  };
}

/** The File slot a File pane joins: the one of its session, or, for a pane with no session (a new `.sql` file), the one of its workspace and root. */
function sameFileOwner(existing: SlotPane, incoming: NewPaneInput): boolean {
  if (incoming.sessionId) return existing.sessionId === incoming.sessionId;
  return existing.sessionId === undefined && existing.workspaceId === incoming.workspaceId && (existing.rootName ?? "") === (incoming.rootName ?? "");
}

/**
 * Opens a companion beside the slot that asked. A File pane joins the File slot already open for its session: its
 * files merge into that slot's tabs and it takes focus. Everything else, and the first File pane of a session, opens
 * in a new slot to the right; when the grid is full it takes an empty slot, else the slot of another companion.
 */
function openBeside(state: SlotGridState, originId: string, pane: NewPaneInput): SlotGridState {
  const positions = listSlots(state);
  if (pane.kind === "file" && (pane.sessionId || pane.workspaceId)) {
    const existing = positions.find((p) => p.pane.kind === "file" && sameFileOwner(p.pane, pane));
    if (existing) {
      const merged = mergeFileTabs(existing.pane.files ?? [], pane.files ?? [], (path) => slotHasUnsaved(existing.pane.id, path));
      const cols = cloneColumns(state.columns);
      const col = cols[existing.colIndex];
      if (!col) return state;
      const slots = [...col.slots];
      slots[existing.rowIndex] = { ...existing.pane, files: merged.files, activeFile: merged.active };
      cols[existing.colIndex] = { ...col, slots };
      return {
        ...state,
        columns: cols,
        activeSlotId: existing.pane.id,
        maximizedSlotId: state.maximizedSlotId && state.maximizedSlotId !== existing.pane.id ? null : state.maximizedSlotId,
      };
    }
  }
  const split = splitSlot(state, originId, "right", pane);
  if (split !== state) return split;
  const spare = positions.find((p) => p.pane.kind === "empty") ?? positions.find((p) => p.pane.kind !== "session" && p.pane.id !== originId);
  return spare ? openInSlot(state, pane, spare.pane.id) : state;
}

/** How a screen an agent asked for fits the grid: already shown, opened beside, or there is no room that does not take something over. */
export type AgentOpenOutcome = "shown" | "opened" | "blocked";

/**
 * Opens the slot of a screen an agent asked for, without moving the user: the active slot, its focus and the layout stay
 * as they are (agent-ui §7). A slot of the same kind and workspace is reused as it is. Otherwise the screen splits to the
 * right of the active slot, or takes an empty one. A maximized slot or a full grid is `blocked`: the frame offers the
 * user an Open chip instead of replacing anything.
 */
export function openAgentScreen(state: SlotGridState, pane: NewPaneInput): { readonly state: SlotGridState; readonly outcome: AgentOpenOutcome } {
  const positions = listSlots(state);
  const existing = positions.find((p) => p.pane.kind === pane.kind && p.pane.workspaceId === pane.workspaceId);
  // A maximized slot hides every other: the screen is only in view when it is that slot.
  if (state.maximizedSlotId !== null && existing?.pane.id !== state.maximizedSlotId) return { state, outcome: "blocked" };
  if (existing) return { state, outcome: "shown" };
  const split = splitSlot(state, state.activeSlotId, "right", pane);
  if (split !== state) return { state: { ...split, activeSlotId: state.activeSlotId }, outcome: "opened" };
  const empty = positions.find((p) => p.pane.kind === "empty");
  if (!empty) return { state, outcome: "blocked" };
  return { state: { ...openInSlot(state, pane, empty.pane.id), activeSlotId: state.activeSlotId }, outcome: "opened" };
}

/** Kinds whose slot holds work the user may be in the middle of: a session, an editor, a form. */
const KEEP_KINDS: ReadonlySet<string> = new Set(["session", "file", "ssh", "subagents"]);

/**
 * The user's own "Open" on the chip. It still never replaces the slot they are in or one with unsaved work: it restores a
 * maximized slot first, then opens beside, then takes an empty slot or a view with nothing to lose. With no such slot the
 * grid is left alone and the outcome stays `blocked`.
 */
export function openAgentScreenFromChip(state: SlotGridState, pane: NewPaneInput): { readonly state: SlotGridState; readonly outcome: AgentOpenOutcome } {
  const restored = state.maximizedSlotId === null ? state : { ...state, maximizedSlotId: null };
  const direct = openAgentScreen(restored, pane);
  if (direct.outcome !== "blocked") return direct;
  const spare = listSlots(restored).find((p) => p.pane.id !== restored.activeSlotId && !KEEP_KINDS.has(p.pane.kind) && unsavedOfSlot(p.pane.id) === undefined);
  if (!spare) return { state, outcome: "blocked" };
  return { state: { ...openInSlot(restored, pane, spare.pane.id), activeSlotId: restored.activeSlotId }, outcome: "opened" };
}

/**
 * What opening a workspace's Memory slot does: focus it when it is open, reuse the Memory slot of another workspace,
 * else open one beside the main slot. `open_companion` alone would only focus a Memory slot of the wrong workspace.
 */
export function memoryOpenAction(state: SlotGridState, pane: NewPaneInput): SlotGridAction {
  const memory = listSlots(state).filter((p) => p.pane.kind === "memory");
  const same = memory.find((p) => p.pane.workspaceId === pane.workspaceId);
  if (same) return { type: "focus_slot", slotId: same.pane.id };
  const other = memory[0];
  if (other) return { type: "open_in_slot", pane, targetSlotId: other.pane.id };
  return { type: "open_companion", pane };
}

export function slotGridReducer(state: SlotGridState, action: SlotGridAction): SlotGridState {
  switch (action.type) {
    case "focus_slot": {
      if (!findSlotPosition(state, action.slotId)) return state;
      return { ...state, activeSlotId: action.slotId };
    }
    case "focus_index": {
      const positions = listSlots(state);
      const target = positions[action.index];
      if (!target) return state;
      return {
        ...state,
        activeSlotId: target.pane.id,
        maximizedSlotId: state.maximizedSlotId && state.maximizedSlotId !== target.pane.id ? null : state.maximizedSlotId,
      };
    }
    case "apply_preset":
      return applyPreset(state, action.preset, action.fillWith);
    case "split_slot":
      return splitSlot(state, action.slotId, action.direction, action.pane);
    case "toggle_maximize": {
      if (!findSlotPosition(state, action.slotId)) return state;
      return {
        ...state,
        activeSlotId: action.slotId,
        maximizedSlotId: state.maximizedSlotId === action.slotId ? null : action.slotId,
      };
    }
    case "close_slot":
      return closeSlot(state, action.slotId);
    case "move_slot":
      return moveSlot(state, action.slotId, action.direction);
    case "make_main":
      return makeMain(state, action.slotId);
    case "drop_slot":
      return dropSlot(state, action.sourceSlotId, action.target);
    case "open_in_slot":
      return openInSlot(state, action.pane, action.targetSlotId);
    case "open_companion":
      return openCompanion(state, action.pane);
    case "open_new_slot":
      return openNewSlot(state, action.slotId, action.pane);
    case "open_beside":
      return openBeside(state, action.slotId, action.pane);
    case "resize_columns":
      return setColumnWeights(state, action.index, action.weights);
    case "resize_rows":
      return setRowWeights(state, action.colIndex, action.row, action.weights);
    case "open_agent":
      return (action.restoreAndReuse ? openAgentScreenFromChip(state, action.pane) : openAgentScreen(state, action.pane)).state;
  }
}
