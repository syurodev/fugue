// One row of the result grid (FUG-292). It is memoized on its own props: the row's cells (immutable), the window of columns drawn, and the part of the
// selection that touches it, so scrolling and selecting redraw only the rows that changed. A cell is a text node: no markup, no link.

import { ArrowUpRight } from "lucide-react";
import { memo } from "react";
import { cn } from "../../../../kit";
import type { CellDisplay } from "./cellDisplay";
import { NUMBER_WIDTH, ROW_HEIGHT } from "./gridLayout";
import { displayAt } from "./packedRow";
import type { GridRow } from "./pageStore";

export interface RowSelection {
  readonly col0: number;
  readonly col1: number;
}

export interface GridRowProps {
  /** Prefix of the cells' ids, so the grid can name the focused cell in aria-activedescendant. */
  readonly gridId: string;
  readonly row: GridRow;
  readonly index: number;
  readonly colFrom: number;
  readonly colTo: number;
  readonly offsets: readonly number[];
  readonly widths: readonly number[];
  readonly total: number;
  /** The columns of this row that are selected, or null. */
  readonly selected: RowSelection | null;
  /** The focused cell's column when the focus is on this row, else -1. */
  readonly focusCol: number;
  /** Columns that are foreign keys: the arrow is drawn on a cell whose key is not NULL. */
  readonly fkColumns: ReadonlySet<number>;
  readonly rowSelected: boolean;
}

const CELL_BASE = "absolute top-0 flex items-center gap-1 overflow-hidden border-r border-b border-border-subtle px-2 text-code-small whitespace-pre font-mono";
const NUMERIC = " justify-end text-right kit-tabular";
const TONES: Record<CellDisplay["tone"], string> = {
  normal: " text-fg",
  null: " text-fg-subtle italic",
  empty: " text-fg-subtle italic",
};

// Plain string joins, not a class merger: hundreds of cells are made per scroll frame.
function cellClass(display: CellDisplay, selected: boolean, focused: boolean): string {
  let out = CELL_BASE + (display.numeric ? NUMERIC : " justify-start") + (display.flagged ? " text-status-warning" : TONES[display.tone]);
  if (selected) out += " bg-selected-wash";
  if (focused) out += " outline outline-1 -outline-offset-1 outline-[var(--focus-border)]";
  return out;
}

// A function, not a component: a cell is not a fiber of its own, which saves hundreds of them every time a window of rows is mounted.
function renderCell({ gridId, rowIndex, col, left, width, display, selected, focused, fk }: CellProps) {
  return (
    // biome-ignore lint/a11y/useFocusableInteractive lint/a11y/useSemanticElements: the grid is virtualized and absolutely positioned, which a table element cannot be; the ARIA grid roles carry its structure and the grid itself holds the one focus (aria-activedescendant)
    <div
      key={col}
      role="gridcell"
      id={`${gridId}-r${rowIndex}c${col}`}
      aria-colindex={col + 2}
      aria-selected={selected}
      data-c={col}
      data-tone={display.tone}
      data-kind={display.kind}
      data-cut={display.cut ? "true" : undefined}
      data-flagged={display.flagged ? "true" : undefined}
      style={{ left, width, height: ROW_HEIGHT }}
      className={cellClass(display, selected, focused)}
    >
      <span className="min-w-0 truncate">{display.text}</span>
      {display.cut ? (
        <span data-part="cut-marker" title="Value is cut; open it to read all" className="shrink-0 rounded-xs bg-fill-soft px-1 text-[10px] text-fg-muted">
          cut
        </span>
      ) : null}
      {fk ? (
        <span
          data-part="fk-arrow"
          data-fk-cell
          className="inline-flex shrink-0 rounded-xs p-1 text-icon-muted hover:bg-hover-wash"
          title="Open the referenced row"
        >
          <ArrowUpRight className="size-[var(--icon-xs)]" strokeWidth={1.75} aria-hidden />
        </span>
      ) : null}
    </div>
  );
}

interface CellProps {
  readonly gridId: string;
  readonly rowIndex: number;
  readonly col: number;
  readonly left: number;
  readonly width: number;
  readonly display: CellDisplay;
  readonly selected: boolean;
  readonly focused: boolean;
  readonly fk: boolean;
}

function GridRowViewImpl(p: GridRowProps) {
  const cells = [];
  for (let col = p.colFrom; col <= p.colTo; col++) {
    const display = displayAt(p.row, col);
    if (!display) continue;
    cells.push(
      renderCell({
        gridId: p.gridId,
        rowIndex: p.index,
        col,
        left: p.offsets[col] ?? 0,
        width: p.widths[col] ?? 0,
        display,
        selected: p.selected !== null && col >= p.selected.col0 && col <= p.selected.col1,
        focused: p.focusCol === col,
        fk: p.fkColumns.has(col) && display.kind !== "null",
      }),
    );
  }
  return (
    // biome-ignore lint/a11y/useFocusableInteractive lint/a11y/useSemanticElements: the grid is virtualized and absolutely positioned, which a table element cannot be; the ARIA grid roles carry its structure and the grid itself holds the one focus (aria-activedescendant)
    <div
      role="row"
      aria-rowindex={p.index + 2}
      data-r={p.index}
      className={p.index % 2 === 1 ? "absolute top-0 left-0 bg-fill-soft/50" : "absolute top-0 left-0"}
      style={{ transform: `translateY(${p.index * ROW_HEIGHT}px)`, height: ROW_HEIGHT, width: NUMBER_WIDTH + p.total }}
    >
      {/* biome-ignore lint/a11y/useFocusableInteractive lint/a11y/useSemanticElements: see the row */}
      <div
        role="rowheader"
        data-rownum={p.index}
        // Above the cells that scroll under it, below the header (z-sticky).
        style={{ width: NUMBER_WIDTH, height: ROW_HEIGHT, zIndex: 2 }}
        className={cn(
          "sticky left-0 flex cursor-default items-center justify-end border-r border-b border-border bg-canvas-bg px-2 text-caption text-fg-subtle kit-tabular select-none",
          p.rowSelected && "bg-selected-wash text-fg",
        )}
      >
        {p.index + 1}
      </div>
      <div className="absolute top-0" style={{ left: NUMBER_WIDTH, width: p.total, height: ROW_HEIGHT }}>
        {cells}
      </div>
    </div>
  );
}

export const GridRowView = memo(GridRowViewImpl, (a, b) => {
  return (
    a.gridId === b.gridId &&
    a.row === b.row &&
    a.index === b.index &&
    a.colFrom === b.colFrom &&
    a.colTo === b.colTo &&
    a.offsets === b.offsets &&
    a.widths === b.widths &&
    a.total === b.total &&
    a.focusCol === b.focusCol &&
    a.fkColumns === b.fkColumns &&
    a.rowSelected === b.rowSelected &&
    (a.selected === b.selected || (a.selected !== null && b.selected !== null && a.selected.col0 === b.selected.col0 && a.selected.col1 === b.selected.col1))
  );
});
