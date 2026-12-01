import type { SlotColumn, SlotDirection, SlotGridState, SlotKind, SlotPane, SlotPosition, SlotPreset } from "./types";

export const MAX_GRID_COLUMNS = 3;
export const MAX_ROWS_PER_COLUMN = 2;

export type NewPaneInput = Omit<SlotPane, "id">;

export type SlotGridAction =
  | { readonly type: "focus_slot"; readonly slotId: string }
  | { readonly type: "focus_index"; readonly index: number }
  | { readonly type: "apply_preset"; readonly preset: Exclude<SlotPreset, "custom">; readonly fillWith?: NewPaneInput[] }
  | { readonly type: "split_slot"; readonly slotId: string; readonly direction: "right" | "down"; readonly pane?: NewPaneInput }
  | { readonly type: "toggle_maximize"; readonly slotId: string }
  | { readonly type: "close_slot"; readonly slotId: string }
  | { readonly type: "move_slot"; readonly slotId: string; readonly direction: SlotDirection }
  | { readonly type: "make_main"; readonly slotId: string }
  | { readonly type: "open_in_slot"; readonly pane: NewPaneInput; readonly targetSlotId?: string }
  | { readonly type: "open_companion"; readonly pane: NewPaneInput };

function makeEmptyPane(id: string): SlotPane {
  return {
    id,
    kind: "empty",
    title: "Empty slot",
    subtitle: "Select a session or view",
  };
}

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

export function listSlots(state: SlotGridState): SlotPosition[] {
  const out: SlotPosition[] = [];
  let flatIndex = 0;
  for (let colIndex = 0; colIndex < state.columns.length; colIndex++) {
    const col = state.columns[colIndex];
    if (!col) continue;
    for (let rowIndex = 0; rowIndex < col.slots.length; rowIndex++) {
      const pane = col.slots[rowIndex];
      if (!pane) continue;
      out.push({ colIndex, rowIndex, flatIndex: flatIndex++, pane });
    }
  }
  return out;
}

export function findSlotPosition(state: SlotGridState, slotId: string): SlotPosition | undefined {
  return listSlots(state).find((pos) => pos.pane.id === slotId);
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

function normalizeColumns(
  columns: SlotColumn[],
  fallbackActiveId: string,
  maximizedSlotId: string | null,
): Pick<SlotGridState, "columns" | "activeSlotId" | "maximizedSlotId"> {
  const nonEmpty = columns.filter((col) => col.slots.length > 0);
  const finalCols = nonEmpty.map((col, idx) => ({ ...col, id: `col-${idx}` }));
  const allIds = new Set(finalCols.flatMap((c) => c.slots.map((s) => s.id)));

  const activeSlotId = allIds.has(fallbackActiveId) ? fallbackActiveId : (finalCols[0]?.slots[0]?.id ?? "");
  const nextMaximized = maximizedSlotId && allIds.has(maximizedSlotId) ? maximizedSlotId : null;

  return {
    columns: finalCols,
    activeSlotId,
    maximizedSlotId: nextMaximized,
  };
}

function cloneColumns(columns: readonly SlotColumn[]): SlotColumn[] {
  return columns.map((col) => ({
    ...col,
    slots: [...col.slots],
  }));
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
  if (pane.sessionId) {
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
    case "open_in_slot":
      return openInSlot(state, action.pane, action.targetSlotId);
    case "open_companion":
      return openCompanion(state, action.pane);
  }
}

export function slotKindLabel(kind: SlotKind): string {
  switch (kind) {
    case "session":
      return "Session";
    case "inbox":
      return "Inbox";
    case "tasks":
      return "Tasks";
    case "accounts":
      return "Accounts";
    case "vault":
      return "Vault";
    case "settings":
      return "Settings";
    case "empty":
      return "Empty";
  }
}
