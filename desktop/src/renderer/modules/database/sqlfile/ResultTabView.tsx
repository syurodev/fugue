// One result tab of a SQL file (FUG-293): the rows in the shared grid, or the server's error, or what a statement without rows did. Everything the
// server or a statement produced is untrusted text: a message, a notice, a cell. It shows as text with hidden characters visible and is never a link.

import { Download } from "lucide-react";
import { useState } from "react";
import { Badge, Button, ServerText, Spinner, Tooltip } from "../../../../kit";
import type { FullCellVM } from "../../../data";
import type { DbEngineSpec } from "../engines";
import { CellViewer, type OpenCell } from "../grid/CellViewer";
import { cellAt } from "../grid/packedRow";
import { ROW_CAP, shouldLoadMore } from "../grid/pageStore";
import { ResultGrid } from "../grid/ResultGrid";
import type { ResultTab } from "./resultTabs";
import { CURSOR_NOTE, noRowsLine, warningLines } from "./resultText";

const fmt = (n: number) => n.toLocaleString("en-US");

export interface ResultTabViewProps {
  readonly tab: ResultTab;
  readonly spec: DbEngineSpec;
  readonly loadingMore: boolean;
  readonly onLoadMore: (id: string) => void;
  readonly onExport: (tab: ResultTab) => void;
  readonly onJump: () => void;
  readonly loadCell: (tab: ResultTab, row: number, col: number) => Promise<FullCellVM>;
}

export function ResultTabView({ tab, spec, loadingMore, onLoadMore, onExport, onJump, loadCell }: ResultTabViewProps) {
  const [viewing, setViewing] = useState<OpenCell | null>(null);
  const { result, grid } = tab;
  const columns = grid.columns;

  if (result.error) {
    return (
      <div data-part="result-error" className="flex min-h-0 flex-1 flex-col gap-sm overflow-auto p-md">
        <div role="alert" data-part="statement-error" className="flex flex-col gap-xs rounded-lg bg-tone-danger-bg p-md text-small text-tone-danger-fg">
          <span className="font-medium">
            The server refused the statement
            {result.error.sqlState ? <span className="ms-1 font-mono text-code-small">({result.error.sqlState})</span> : null}
          </span>
          {result.error.message !== "" ? <ServerText text={result.error.message} mono max={2000} /> : null}
        </div>
        {result.error.position > 0 ? (
          <div>
            <Button size="sm" variant="bordered" onClick={onJump} data-part="go-to-error">
              Go to the error
            </Button>
          </div>
        ) : null}
      </div>
    );
  }

  const remarks = warningLines(result);
  return (
    <div data-part="result-body" data-kind={result.kind} className="flex min-h-0 flex-1 flex-col">
      {columns.length === 0 ? (
        <div data-part="result-message" className="flex flex-col gap-xs p-md text-small text-fg">
          <span>{noRowsLine(result)}</span>
        </div>
      ) : (
        <div className="relative flex min-h-0 flex-1 flex-col">
          <ResultGrid
            key={tab.id}
            columns={columns}
            rows={grid.rows}
            sort={null}
            onOpenCell={(row, col) => {
              const packed = grid.rows[row];
              const cell = packed ? cellAt(packed, col) : undefined;
              const column = columns[col];
              if (cell && column) setViewing({ row, col, cell, column });
            }}
            onNearEnd={(last) => {
              if (tab.pageable && shouldLoadMore(grid, last, loadingMore)) onLoadMore(tab.id);
            }}
            onExport={result.kind === "read" ? () => onExport(tab) : undefined}
            dialect={spec.workbench.sql}
            sqlTable={null}
            ariaLabel={`Rows of ${tab.title}`}
          />
          {grid.rows.length === 0 ? (
            <p data-part="grid-empty" className="m-0 p-md text-small text-fg-muted">
              The statement returned no rows.
            </p>
          ) : null}
        </div>
      )}
      {remarks.map((line) => (
        <p
          key={line}
          role="status"
          data-part="result-warning"
          className="m-0 border-t border-border-subtle bg-tone-warning-bg px-md py-xs text-caption text-tone-warning-fg"
        >
          {line}
        </p>
      ))}
      {result.notices.length > 0 ? (
        <ul data-part="result-notices" className="m-0 flex list-none flex-col gap-xxs border-t border-border-subtle p-0 px-md py-xs text-caption text-fg-muted">
          {result.notices.map((n, i) => (
            // biome-ignore lint/suspicious/noArrayIndexKey: the notices are a fixed list of server text, and two can be equal
            <li key={`${i}:${n}`}>
              <ServerText text={n} mono max={600} />
            </li>
          ))}
        </ul>
      ) : null}
      <div data-part="result-footer" className="flex items-center gap-sm border-t border-border-subtle px-md py-xs text-caption text-fg-muted">
        {columns.length > 0 ? (
          <span className="kit-tabular" data-part="loaded-count">
            {fmt(grid.rows.length)} {grid.rows.length === 1 ? "row" : "rows"}
          </span>
        ) : result.rowsAffected !== null ? (
          <span className="kit-tabular">{fmt(result.rowsAffected)} affected</span>
        ) : null}
        <span className="kit-tabular" data-part="result-duration">
          {fmt(result.durationMs)} ms
        </span>
        <Badge variant="neutral" code>
          {result.kind}
        </Badge>
        {loadingMore ? (
          <span className="inline-flex items-center gap-1" role="status">
            <Spinner size="xs" label="Loading more rows" /> Loading more…
          </span>
        ) : null}
        {grid.capped ? (
          <span role="status" data-part="row-cap" className="text-status-warning">
            Stopped at {fmt(ROW_CAP)} rows. Export the result to get all of them.
          </span>
        ) : null}
        {columns.length > 0 && !tab.pageable && result.hasMore ? <span data-part="cursor-note">{CURSOR_NOTE}</span> : null}
        {columns.length > 0 && result.kind === "read" ? (
          <Tooltip content={tab.sql === "" ? "The statement of this result is not known, so it cannot be exported." : "Export this result"} side="top">
            <span className="ms-auto inline-flex" data-part="export-wrap" data-blocked={tab.sql === "" ? "true" : undefined}>
              <Button
                size="xs"
                variant="ghost"
                disabled={tab.sql === ""}
                icon={<Download className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />}
                onClick={() => onExport(tab)}
              >
                Export…
              </Button>
            </span>
          </Tooltip>
        ) : null}
      </div>
      <CellViewer open={viewing} load={(row, col) => loadCell(tab, row, col)} onClose={() => setViewing(null)} />
    </div>
  );
}
