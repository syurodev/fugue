// The result grid, shared by the table workbench and the query editor (FUG-292). It is virtualized in both directions on @tanstack/react-virtual
// (there is no data grid in the shadcn registry, and a table element cannot virtualize columns); the first column is the frozen row number,
// columns resize by dragging, a header click sorts (the owner re-runs with ORDER BY), a cell is selected alone, as a range, as a row or as a column,
// and a copy goes out as TSV, CSV, JSON, Markdown or SQL INSERT. Every cell is a text node (cellDisplay); nothing here renders markup or a link.

import { useVirtualizer } from "@tanstack/react-virtual";
import { ArrowDown, ArrowUp } from "lucide-react";
import { type KeyboardEvent, type PointerEvent, useCallback, useEffect, useId, useMemo, useRef, useState } from "react";
import { Badge, ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuSeparator, ContextMenuTrigger, cn } from "../../../../kit";
import { type ResultColumnVM, visibleText } from "../../../data";
import type { DbSqlDialect } from "../engines";
import type { FkLink } from "../workbench/browseModel";
import { COPY_FORMATS, type CopyFormat, copyAs, copyCellText } from "./copy";
import { GridRowView } from "./GridRowView";
import { clampWidth, HEADER_HEIGHT, initialWidths, MIN_COLUMN_WIDTH, NUMBER_WIDTH, offsetsOf, ROW_HEIGHT } from "./gridLayout";
import { cellAt } from "./packedRow";
import type { GridRow } from "./pageStore";
import { type Bounds, clickCell, clickColumn, clickRow, inRect, moveFocus, type Pos, rectOf, type Selection, selectAll, singleCell } from "./selection";

export interface GridSort {
  readonly col: number;
  readonly desc: boolean;
}

export interface ResultGridProps {
  readonly columns: readonly ResultColumnVM[];
  readonly rows: readonly GridRow[];
  readonly sort: GridSort | null;
  /** A header was clicked: the owner re-runs the query sorted by that column. Absent: headers do not sort. */
  readonly onSort?: ((col: number) => void) | undefined;
  /** The foreign keys of the result's columns, by the column index of each key column. */
  readonly fkLinks?: ReadonlyMap<number, FkLink> | undefined;
  readonly onJump?: ((link: FkLink, row: number) => void) | undefined;
  /** The cell viewer for a cell: reads a cut value whole, lays JSON out. */
  readonly onOpenCell?: ((row: number, col: number) => void) | undefined;
  /** The last row on screen, so the owner can load the next page. */
  /** Opens the export of the whole result; absent: the entry is off. */
  readonly onExport?: (() => void) | undefined;
  readonly onNearEnd?: ((lastVisibleRow: number) => void) | undefined;
  readonly dialect: DbSqlDialect;
  /** The session's string literals do not escape a backslash. */
  readonly noBackslashEscapes?: boolean | undefined;
  /** The table an INSERT names; null when the rows are not one table's. */
  readonly sqlTable: readonly string[] | null;
  readonly ariaLabel: string;
  readonly className?: string | undefined;
}

const NOTICE_MS = 2600;

export function ResultGrid(props: ResultGridProps) {
  const { columns, rows, sort, fkLinks, dialect, sqlTable } = props;
  const scrollRef = useRef<HTMLDivElement>(null);
  const gridId = useId().replaceAll(":", "");
  const [widths, setWidths] = useState<number[]>(() => initialWidths(columns, rows));
  const [selection, setSelection] = useState<Selection | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const dragging = useRef(false);
  const { offsets, total } = useMemo(() => offsetsOf(widths), [widths]);
  const bounds: Bounds = useMemo(() => ({ rows: rows.length, cols: columns.length }), [rows.length, columns.length]);
  const rect = useMemo(() => rectOf(selection, bounds), [selection, bounds]);
  const fkColumns = useMemo(() => new Set(fkLinks?.keys() ?? []), [fkLinks]);

  const rowV = useVirtualizer({ count: rows.length, getScrollElement: () => scrollRef.current, estimateSize: () => ROW_HEIGHT, overscan: 6 });
  const colV = useVirtualizer({
    horizontal: true,
    count: columns.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: (i) => widths[i] ?? MIN_COLUMN_WIDTH,
    paddingStart: NUMBER_WIDTH,
    overscan: 1,
  });
  // The virtualizer reads sizes through estimateSize: tell it when a width changed.
  // biome-ignore lint/correctness/useExhaustiveDependencies: widths is what the measure is about
  useEffect(() => colV.measure(), [colV, widths]);

  const rowItems = rowV.getVirtualItems();
  const colItems = colV.getVirtualItems();
  const lastRow = rowItems.at(-1)?.index ?? -1;
  const { onNearEnd } = props;
  useEffect(() => {
    if (lastRow >= 0) onNearEnd?.(lastRow);
  }, [lastRow, onNearEnd]);
  const colFrom = colItems[0]?.index ?? 0;
  const colTo = colItems.at(-1)?.index ?? -1;

  const flash = useCallback((text: string) => setNotice(text), []);
  useEffect(() => {
    if (notice === null) return;
    const t = setTimeout(() => setNotice(null), NOTICE_MS);
    return () => clearTimeout(t);
  }, [notice]);

  const copy = useCallback(
    (format: CopyFormat | "cell") => {
      if (!rect) return;
      const one = singleCell(selection, bounds);
      let text: string;
      let cut = 0;
      if (format === "cell" && one) {
        const cell = rows[one.row] ? cellAt(rows[one.row] as GridRow, one.col) : undefined;
        if (!cell) return;
        text = copyCellText(cell);
        cut = cell.truncated ? 1 : 0;
      } else {
        const f: CopyFormat = format === "cell" ? "tsv" : format;
        const out = copyAs(f, { columns, rows, rect, table: sqlTable, dialect, noBackslashEscapes: props.noBackslashEscapes ?? false });
        text = out.text;
        cut = out.cutCells;
      }
      void navigator.clipboard?.writeText(text).then(
        () => flash(`Copied${cut > 0 ? `, ${cut} cut ${cut === 1 ? "value" : "values"} only in part` : ""}`),
        () => flash("The clipboard refused the copy"),
      );
    },
    [rect, selection, bounds, rows, columns, sqlTable, dialect, flash, props.noBackslashEscapes],
  );

  const reveal = useCallback(
    (pos: Pos) => {
      rowV.scrollToIndex(pos.row, { align: "auto" });
      colV.scrollToIndex(pos.col, { align: "auto" });
    },
    [rowV, colV],
  );

  const posOf = (target: EventTarget | null): { cell?: Pos; row?: number } => {
    const el = target instanceof Element ? target : null;
    const cell = el?.closest<HTMLElement>("[data-c]");
    const rowEl = el?.closest<HTMLElement>("[data-r]");
    if (cell && rowEl) return { cell: { row: Number(rowEl.dataset.r), col: Number(cell.dataset.c) } };
    const num = el?.closest<HTMLElement>("[data-rownum]");
    return num ? { row: Number(num.dataset.rownum) } : {};
  };

  const onPointerDown = (event: PointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    const hit = posOf(event.target);
    const fk = event.target instanceof Element && event.target.closest("[data-fk-cell]");
    if (hit.cell && fk) {
      const link = fkLinks?.get(hit.cell.col);
      if (link) props.onJump?.(link, hit.cell.row);
      return;
    }
    if (hit.cell) {
      dragging.current = true;
      setSelection((prev) => clickCell(prev, hit.cell as Pos, event.shiftKey));
    } else if (hit.row !== undefined) {
      setSelection((prev) => clickRow(prev, hit.row as number, event.shiftKey));
    }
  };
  const onPointerOver = (event: PointerEvent<HTMLDivElement>) => {
    if (!dragging.current) return;
    const { cell } = posOf(event.target);
    if (cell) setSelection((prev) => (prev ? { ...prev, mode: "cells", focus: cell } : prev));
  };
  useEffect(() => {
    const stop = () => {
      dragging.current = false;
    };
    window.addEventListener("pointerup", stop);
    return () => window.removeEventListener("pointerup", stop);
  }, []);

  const onContextMenu = (event: React.MouseEvent<HTMLDivElement>) => {
    const { cell } = posOf(event.target);
    if (cell && !inRect(rect, cell.row, cell.col)) setSelection(clickCell(null, cell, false));
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.nativeEvent.isComposing) return;
    const mod = event.ctrlKey || event.metaKey;
    const move = (dRow: number, dCol: number) => {
      event.preventDefault();
      const next = moveFocus(selection, dRow, dCol, event.shiftKey, bounds);
      setSelection(next);
      if (next) reveal(next.focus);
    };
    switch (event.key) {
      case "ArrowDown":
        return move(1, 0);
      case "ArrowUp":
        return move(-1, 0);
      case "ArrowRight":
        return move(0, 1);
      case "ArrowLeft":
        return move(0, -1);
      case "PageDown":
        return move(Math.max(1, Math.floor((scrollRef.current?.clientHeight ?? 400) / ROW_HEIGHT) - 2), 0);
      case "PageUp":
        return move(-Math.max(1, Math.floor((scrollRef.current?.clientHeight ?? 400) / ROW_HEIGHT) - 2), 0);
      case "Home":
        return move(0, -columns.length);
      case "End":
        return move(0, columns.length);
      case "Enter":
      case " ": {
        const one = singleCell(selection, bounds);
        if (one) {
          event.preventDefault();
          props.onOpenCell?.(one.row, one.col);
        }
        return;
      }
      default:
        if (mod && event.key.toLowerCase() === "a") {
          event.preventDefault();
          setSelection(selectAll());
        } else if (mod && event.key.toLowerCase() === "c") {
          event.preventDefault();
          copy("cell");
        }
    }
  };

  const onHeaderClick = (col: number, event: React.MouseEvent) => {
    if (event.shiftKey || event.ctrlKey || event.metaKey) setSelection((prev) => clickColumn(prev, col, event.shiftKey));
    else props.onSort?.(col);
  };

  const startResize = (col: number, event: PointerEvent<HTMLDivElement>) => {
    event.preventDefault();
    event.stopPropagation();
    const startX = event.clientX;
    const startW = widths[col] ?? MIN_COLUMN_WIDTH;
    const move = (e: globalThis.PointerEvent) => setWidths((w) => w.map((x, i) => (i === col ? clampWidth(startW + e.clientX - startX) : x)));
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };

  const one = singleCell(selection, bounds);
  const focus = selection?.focus;

  return (
    <div className={cn("relative flex min-h-0 min-w-0 flex-1 flex-col", props.className)} data-part="result-grid">
      <ContextMenu>
        <ContextMenuTrigger
          render={
            // biome-ignore lint/a11y/useFocusableInteractive lint/a11y/useSemanticElements: the grid is virtualized and absolutely positioned, which a table element cannot be; the ARIA grid roles carry its structure and the grid itself holds the one focus (aria-activedescendant)
            <div
              ref={scrollRef}
              role="grid"
              tabIndex={0}
              aria-activedescendant={focus ? `${gridId}-r${focus.row}c${focus.col}` : undefined}
              aria-label={props.ariaLabel}
              aria-rowcount={rows.length + 1}
              aria-colcount={columns.length + 1}
              aria-multiselectable
              data-part="grid-scroll"
              className="kit-focus-ring relative min-h-0 flex-1 overflow-auto bg-canvas-bg outline-none"
              onPointerDown={onPointerDown}
              onPointerOver={onPointerOver}
              onContextMenu={onContextMenu}
              onKeyDown={onKeyDown}
              onDoubleClick={(e) => {
                const { cell } = posOf(e.target);
                if (cell) props.onOpenCell?.(cell.row, cell.col);
              }}
            />
          }
        >
          {/* biome-ignore lint/a11y/useFocusableInteractive lint/a11y/useSemanticElements: the grid is virtualized and absolutely positioned, which a table element cannot be; the ARIA grid roles carry its structure and the grid itself holds the one focus (aria-activedescendant) */}
          <div
            role="row"
            aria-rowindex={1}
            className="sticky top-0 z-sticky border-b border-border bg-surface-base"
            style={{ height: HEADER_HEIGHT, width: NUMBER_WIDTH + total }}
          >
            {/* biome-ignore lint/a11y/useFocusableInteractive lint/a11y/useSemanticElements: the grid is virtualized and absolutely positioned, which a table element cannot be; the ARIA grid roles carry its structure and the grid itself holds the one focus (aria-activedescendant) */}
            <div
              role="columnheader"
              className="sticky left-0 flex items-center justify-end border-r border-border bg-surface-base px-2 text-caption text-fg-subtle select-none"
              style={{ width: NUMBER_WIDTH, height: HEADER_HEIGHT, zIndex: 1 }}
            >
              #
            </div>
            {colItems.map((item) => (
              <HeaderCell
                key={item.index}
                column={columns[item.index]}
                index={item.index}
                left={offsets[item.index] ?? 0}
                width={widths[item.index] ?? MIN_COLUMN_WIDTH}
                sort={sort?.col === item.index ? sort : null}
                sortable={props.onSort !== undefined}
                selected={rect !== null && selection?.mode === "cols" && item.index >= rect.col0 && item.index <= rect.col1}
                onClick={onHeaderClick}
                onResize={startResize}
              />
            ))}
          </div>
          <div className="relative" style={{ height: rowV.getTotalSize(), width: NUMBER_WIDTH + total }}>
            {rowItems.map((item) => {
              const row = rows[item.index];
              if (!row) return null;
              const inRows = rect !== null && item.index >= rect.row0 && item.index <= rect.row1;
              return (
                <GridRowView
                  key={item.index}
                  gridId={gridId}
                  row={row}
                  index={item.index}
                  colFrom={colFrom}
                  colTo={colTo}
                  offsets={offsets}
                  widths={widths}
                  total={total}
                  selected={inRows && rect ? { col0: rect.col0, col1: rect.col1 } : null}
                  focusCol={focus && focus.row === item.index ? focus.col : -1}
                  fkColumns={fkColumns}
                  rowSelected={inRows && selection?.mode === "rows"}
                />
              );
            })}
          </div>
        </ContextMenuTrigger>
        <ContextMenuContent data-part="grid-menu" side="bottom" align="start">
          <ContextMenuItem disabled={!rect} onClick={() => copy("cell")}>
            {one ? "Copy value" : "Copy"}
          </ContextMenuItem>
          {COPY_FORMATS.map((f) => (
            <ContextMenuItem key={f.id} disabled={!rect || (f.id === "sql" && sqlTable === null)} onClick={() => copy(f.id)}>
              Copy as {f.label}
            </ContextMenuItem>
          ))}
          <ContextMenuSeparator />
          <ContextMenuItem disabled={!one} onClick={() => one && props.onOpenCell?.(one.row, one.col)}>
            Open in viewer
          </ContextMenuItem>
          <ContextMenuItem disabled={!props.onExport} onClick={() => props.onExport?.()}>
            Export…
          </ContextMenuItem>
        </ContextMenuContent>
      </ContextMenu>
      {notice ? (
        <div role="status" className="pointer-events-none absolute right-3 bottom-3" data-part="grid-notice">
          <Badge variant="neutral">{notice}</Badge>
        </div>
      ) : null}
    </div>
  );
}

interface HeaderCellProps {
  readonly column: ResultColumnVM | undefined;
  readonly index: number;
  readonly left: number;
  readonly width: number;
  readonly sort: GridSort | null;
  readonly sortable: boolean;
  readonly selected: boolean;
  readonly onClick: (col: number, event: React.MouseEvent) => void;
  readonly onResize: (col: number, event: PointerEvent<HTMLDivElement>) => void;
}

function HeaderCell({ column, index, left, width, sort, sortable, selected, onClick, onResize }: HeaderCellProps) {
  if (!column) return null;
  const Arrow = sort?.desc ? ArrowDown : ArrowUp;
  return (
    // biome-ignore lint/a11y/useFocusableInteractive lint/a11y/useSemanticElements: the grid is virtualized and absolutely positioned, which a table element cannot be; the ARIA grid roles carry its structure and the grid itself holds the one focus (aria-activedescendant)
    <div
      role="columnheader"
      aria-colindex={index + 2}
      aria-sort={sort ? (sort.desc ? "descending" : "ascending") : undefined}
      data-col-head={index}
      className={cn("absolute top-0 flex items-center border-r border-border-subtle", selected && "bg-selected-wash")}
      style={{ left: NUMBER_WIDTH + left, width, height: HEADER_HEIGHT }}
    >
      <button
        type="button"
        disabled={!sortable}
        onClick={(event) => onClick(index, event)}
        className={cn(
          "kit-focus-ring flex h-full min-w-0 flex-1 items-center gap-1.5 px-2 text-left text-small font-medium text-fg",
          sortable && "cursor-pointer hover:bg-hover-wash",
        )}
      >
        <span className="min-w-0 truncate">{visibleText(column.name, 120)}</span>
        <span className="min-w-0 shrink-[3] truncate text-caption font-normal text-fg-subtle">{visibleText(column.typeName, 40)}</span>
        {sort ? <Arrow className="ms-auto size-[var(--icon-xs)] shrink-0 text-fg-muted" strokeWidth={2} aria-hidden /> : null}
      </button>
      {/* The resize grip: pointer only; the column's width is not needed to read or use the grid with a keyboard. */}
      <div
        data-part="col-resize"
        aria-hidden
        className="absolute inset-y-0 right-0 w-1.5 cursor-col-resize hover:bg-[var(--focus-border)]"
        onPointerDown={(event) => onResize(index, event)}
      />
    </div>
  );
}
