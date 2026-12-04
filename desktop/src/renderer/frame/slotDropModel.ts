import { cloneColumns, findSlotPosition, listSlots, MAX_GRID_COLUMNS, MAX_ROWS_PER_COLUMN, normalizeColumns } from "./slotGridHelpers";
import type { SlotGridState } from "./types";

export type SlotDropKind = "swap" | "column-before" | "column-after" | "row-before" | "row-after";

export interface SlotDropTarget {
  readonly kind: SlotDropKind;
  readonly targetSlotId: string;
  readonly targetColIndex: number;
  readonly targetRowIndex: number;
}

export interface SlotRect {
  readonly slotId: string;
  readonly colIndex: number;
  readonly rowIndex: number;
  readonly left: number;
  readonly top: number;
  readonly width: number;
  readonly height: number;
}

const HORIZONTAL_EDGE_RATIO = 0.22;
const VERTICAL_EDGE_RATIO = 0.28;

export function canDragSlot(state: SlotGridState, slotId: string): boolean {
  if (state.maximizedSlotId !== null) return false;
  const positions = listSlots(state);
  if (positions.length <= 1) return false;
  const pos = positions.find((p) => p.pane.id === slotId);
  if (!pos) return false;
  return !(pos.colIndex === 0 && pos.rowIndex === 0);
}

export function canDropSlot(state: SlotGridState, sourceSlotId: string, target: SlotDropTarget): boolean {
  if (!canDragSlot(state, sourceSlotId)) return false;
  if (sourceSlotId === target.targetSlotId) return false;

  const sourcePos = findSlotPosition(state, sourceSlotId);
  const targetPos = findSlotPosition(state, target.targetSlotId);
  if (!sourcePos || !targetPos) return false;
  if (targetPos.colIndex !== target.targetColIndex || targetPos.rowIndex !== target.targetRowIndex) return false;

  const sourceCol = state.columns[sourcePos.colIndex];
  const targetCol = state.columns[targetPos.colIndex];
  if (!sourceCol || !targetCol) return false;

  if (target.kind === "swap") {
    // Main slot (0,0) cannot be a swap target via drag; use "Make main" in the arrange menu instead.
    return !(targetPos.colIndex === 0 && targetPos.rowIndex === 0);
  }

  if (target.kind === "column-before" || target.kind === "column-after") {
    // Nothing may appear to the left of the fixed main slot (0,0).
    if (target.kind === "column-before" && targetPos.colIndex === 0) return false;

    const willFreeSourceCol = sourceCol.slots.length === 1;
    const finalColumns = state.columns.length + (willFreeSourceCol ? 0 : 1);
    if (finalColumns > MAX_GRID_COLUMNS) return false;

    if (willFreeSourceCol) {
      const insertAt = target.kind === "column-before" ? targetPos.colIndex : targetPos.colIndex + 1;
      const finalColIdx = sourcePos.colIndex < insertAt ? insertAt - 1 : insertAt;
      if (finalColIdx === sourcePos.colIndex) return false;
    }
    return true;
  }

  // row-before / row-after: cannot insert above the fixed main slot (0,0).
  if (target.kind === "row-before" && targetPos.colIndex === 0 && targetPos.rowIndex === 0) return false;

  if (targetPos.colIndex === sourcePos.colIndex) {
    if (sourcePos.colIndex === 0) return false;
    const insertAt = target.kind === "row-before" ? targetPos.rowIndex : targetPos.rowIndex + 1;
    const finalRowIdx = sourcePos.rowIndex < insertAt ? insertAt - 1 : insertAt;
    return finalRowIdx !== sourcePos.rowIndex;
  }

  return targetCol.slots.length < MAX_ROWS_PER_COLUMN;
}

function findHoveredRect(pointer: { readonly x: number; readonly y: number }, slotRects: readonly SlotRect[]): SlotRect | null {
  if (slotRects.length === 0) return null;

  let minLeft = Infinity;
  let minTop = Infinity;
  let maxRight = -Infinity;
  let maxBottom = -Infinity;

  for (const rect of slotRects) {
    if (rect.width <= 0 || rect.height <= 0) continue;
    if (pointer.x >= rect.left && pointer.x <= rect.left + rect.width && pointer.y >= rect.top && pointer.y <= rect.top + rect.height) {
      return rect;
    }
    if (rect.left < minLeft) minLeft = rect.left;
    if (rect.top < minTop) minTop = rect.top;
    if (rect.left + rect.width > maxRight) maxRight = rect.left + rect.width;
    if (rect.top + rect.height > maxBottom) maxBottom = rect.top + rect.height;
  }

  if (pointer.x < minLeft || pointer.x > maxRight || pointer.y < minTop || pointer.y > maxBottom) {
    return null;
  }

  // Pointer is inside a gutter between slots: pick the closest slot rect.
  let best: SlotRect | null = null;
  let bestDist = Infinity;
  for (const rect of slotRects) {
    if (rect.width <= 0 || rect.height <= 0) continue;
    const dx = Math.max(rect.left - pointer.x, 0, pointer.x - (rect.left + rect.width));
    const dy = Math.max(rect.top - pointer.y, 0, pointer.y - (rect.top + rect.height));
    const dist = dx * dx + dy * dy;
    if (dist < bestDist) {
      bestDist = dist;
      best = rect;
    }
  }
  return best;
}

export function computeSlotDropTarget(
  state: SlotGridState,
  sourceSlotId: string,
  pointer: { readonly x: number; readonly y: number },
  slotRects: readonly SlotRect[],
): SlotDropTarget | null {
  if (!canDragSlot(state, sourceSlotId)) return null;
  const rect = findHoveredRect(pointer, slotRects);
  if (!rect || rect.slotId === sourceSlotId) return null;

  const rx = Math.max(0, Math.min(1, (pointer.x - rect.left) / rect.width));
  const ry = Math.max(0, Math.min(1, (pointer.y - rect.top) / rect.height));

  const hKind: SlotDropKind | null = rx < HORIZONTAL_EDGE_RATIO ? "column-before" : rx > 1 - HORIZONTAL_EDGE_RATIO ? "column-after" : null;
  const vKind: SlotDropKind | null = ry < VERTICAL_EDGE_RATIO ? "row-before" : ry > 1 - VERTICAL_EDGE_RATIO ? "row-after" : null;

  let kind: SlotDropKind = "swap";
  if (hKind && vKind) {
    const hDist = Math.min(rx, 1 - rx);
    const vDist = Math.min(ry, 1 - ry);
    kind = hDist <= vDist ? hKind : vKind;
  } else if (hKind) {
    kind = hKind;
  } else if (vKind) {
    kind = vKind;
  }

  const candidate: SlotDropTarget = {
    kind,
    targetSlotId: rect.slotId,
    targetColIndex: rect.colIndex,
    targetRowIndex: rect.rowIndex,
  };
  return canDropSlot(state, sourceSlotId, candidate) ? candidate : null;
}

export function dropSlot(state: SlotGridState, sourceSlotId: string, target: SlotDropTarget): SlotGridState {
  if (!canDropSlot(state, sourceSlotId, target)) return state;

  if (target.kind === "swap") {
    const sourcePos = findSlotPosition(state, sourceSlotId);
    const targetPos = findSlotPosition(state, target.targetSlotId);
    if (!sourcePos || !targetPos) return state;

    const cols = cloneColumns(state.columns);
    const srcCol = cols[sourcePos.colIndex];
    const dstCol = cols[targetPos.colIndex];
    if (!srcCol || !dstCol) return state;

    const srcSlots = [...srcCol.slots];
    const dstSlots = sourcePos.colIndex === targetPos.colIndex ? srcSlots : [...dstCol.slots];
    srcSlots[sourcePos.rowIndex] = targetPos.pane;
    dstSlots[targetPos.rowIndex] = sourcePos.pane;

    cols[sourcePos.colIndex] = { ...srcCol, slots: srcSlots };
    if (sourcePos.colIndex !== targetPos.colIndex) {
      cols[targetPos.colIndex] = { ...dstCol, slots: dstSlots };
    }

    return {
      ...state,
      columns: cols,
      activeSlotId: sourceSlotId,
      maximizedSlotId: null,
    };
  }

  const sourcePos = findSlotPosition(state, sourceSlotId);
  if (!sourcePos) return state;

  const cols = cloneColumns(state.columns);
  const srcCol = cols[sourcePos.colIndex];
  if (!srcCol) return state;

  const remainingSourceSlots = srcCol.slots.filter((s) => s.id !== sourceSlotId);
  const sourceColEmptied = remainingSourceSlots.length === 0;
  cols[sourcePos.colIndex] = { ...srcCol, slots: remainingSourceSlots };

  if (target.kind === "column-before" || target.kind === "column-after") {
    let insertColIndex = target.kind === "column-before" ? target.targetColIndex : target.targetColIndex + 1;
    if (sourceColEmptied && sourcePos.colIndex < insertColIndex) {
      insertColIndex--;
    }
    const nonEmpty = cols.filter((col) => col.slots.length > 0);
    nonEmpty.splice(insertColIndex, 0, {
      id: `col-${nonEmpty.length}`,
      widthWeight: 1,
      slots: [sourcePos.pane],
    });
    const normalized = normalizeColumns(nonEmpty, sourceSlotId, null);
    return {
      ...normalized,
      nextIdSeq: state.nextIdSeq,
    };
  }

  const targetCol = cols[target.targetColIndex];
  if (!targetCol) return state;
  const nextTargetSlots = [...targetCol.slots];
  const anchorIndex = nextTargetSlots.findIndex((s) => s.id === target.targetSlotId);
  if (anchorIndex === -1) return state;
  const insertRowIndex = target.kind === "row-before" ? anchorIndex : anchorIndex + 1;
  nextTargetSlots.splice(insertRowIndex, 0, sourcePos.pane);
  cols[target.targetColIndex] = { ...targetCol, slots: nextTargetSlots };

  const normalized = normalizeColumns(cols, sourceSlotId, null);
  return {
    ...normalized,
    nextIdSeq: state.nextIdSeq,
  };
}
