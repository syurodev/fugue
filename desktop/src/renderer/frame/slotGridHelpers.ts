import type { NewPaneInput, SlotPane } from "../slot";
import type { SlotColumn, SlotGridState, SlotPosition } from "./types";

export const MAX_GRID_COLUMNS = 3;
export const MAX_ROWS_PER_COLUMN = 2;

export function makeEmptyPane(id: string): SlotPane {
  return {
    id,
    kind: "empty",
    title: "Empty slot",
    subtitle: "Select a session or view",
  };
}

export function makePane(id: string, input?: NewPaneInput): SlotPane {
  return input ? { ...input, id } : makeEmptyPane(id);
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

export function normalizeColumns(
  columns: SlotColumn[],
  fallbackActiveId: string,
  maximizedSlotId: string | null,
): Pick<SlotGridState, "columns" | "activeSlotId" | "maximizedSlotId"> {
  const nonEmpty = columns.filter((col) => col.slots.length > 0);
  // A row weight only means something while every row has one: a column that gained or lost a row starts equal again.
  const finalCols = nonEmpty.map(
    ({ heightWeights, ...col }, idx): SlotColumn => ({
      ...col,
      ...(heightWeights?.length === col.slots.length ? { heightWeights } : {}),
      id: `col-${idx}`,
    }),
  );
  const allIds = new Set(finalCols.flatMap((c) => c.slots.map((s) => s.id)));

  const activeSlotId = allIds.has(fallbackActiveId) ? fallbackActiveId : (finalCols[0]?.slots[0]?.id ?? "");
  const nextMaximized = maximizedSlotId && allIds.has(maximizedSlotId) ? maximizedSlotId : null;

  return {
    columns: finalCols,
    activeSlotId,
    maximizedSlotId: nextMaximized,
  };
}

export function cloneColumns(columns: readonly SlotColumn[]): SlotColumn[] {
  return columns.map((col) => ({
    ...col,
    slots: [...col.slots],
  }));
}
