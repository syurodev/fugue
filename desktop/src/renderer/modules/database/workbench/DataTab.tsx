// The Data tab of the table workbench (FUG-292): the WHERE bar with column completion, the row count (the server's estimate, and an exact count
// on request), and the shared result grid. The filter is the user's own SQL and goes to the host as typed; the host wraps it and refuses a second
// statement. Sorting re-runs the browse with the column's index. A foreign key cell has an arrow that opens the referenced row in a new tab.

import { Download, Loader2, X } from "lucide-react";
import { useMemo, useState } from "react";
import { Banner, Button, CodeLine, type CodeLineSuggestion, ServerText, Spinner, Tooltip } from "../../../../kit";
import { type DbConnectionVM, type DbFailure, dbFailureText, type TableDescriptionVM } from "../../../data";
import { useEngines } from "../engines";
import { openExport } from "../export";
import { CellViewer, type OpenCell } from "../grid/CellViewer";
import { cellAt, unpackRow } from "../grid/packedRow";
import { ROW_CAP } from "../grid/pageStore";
import { ResultGrid } from "../grid/ResultGrid";
import { databaseViewStore } from "../viewStore";
import { exportSql, fkJump, fkLinksByColumn, sortIndexOf } from "./browseModel";
import type { TableTab } from "./tabs";
import type { TableData } from "./useTableData";

const fmt = (n: number) => n.toLocaleString("en-US");
const PLAIN_NAME = /^[a-z_][a-z0-9_]*$/;

interface DataTabProps {
  readonly tab: TableTab;
  readonly conn: DbConnectionVM | undefined;
  readonly description: TableDescriptionVM | undefined;
  readonly data: TableData;
}

export function DataTab({ tab, conn, description, data }: DataTabProps) {
  const engines = useEngines();
  const spec = engines.byWire(conn?.engine ?? "postgres");
  const [draft, setDraft] = useState("");
  const [viewing, setViewing] = useState<OpenCell | null>(null);
  // What the bar shows follows the filter that ran (a foreign key jump fills it), until the user types again.
  const [shownApplied, setShownApplied] = useState("");
  if (shownApplied !== data.applied) {
    setShownApplied(data.applied);
    setDraft(data.applied);
  }

  const suggestions = useMemo<CodeLineSuggestion[]>(
    () =>
      (description?.columns ?? []).map((c) => ({
        label: c.name.display,
        apply: PLAIN_NAME.test(c.name.name) ? c.name.name : spec.workbench.sql.quoteIdentifier(c.name.name),
        detail: c.type,
      })),
    [description, spec],
  );
  const links = useMemo(() => fkLinksByColumn(description, data.grid.columns), [description, data.grid.columns]);
  const sqlTable = useMemo(() => [tab.schema, tab.table] as const, [tab.schema, tab.table]);

  const onJump = (link: Parameters<typeof fkJump>[0], row: number) => {
    const packed = data.grid.rows[row];
    const cells = packed ? unpackRow(packed) : undefined;
    const jump = cells ? fkJump(link, cells, { schema: tab.schema, table: tab.table }) : null;
    if (!jump) return;
    databaseViewStore.getState().openTable({
      connectionId: tab.connectionId,
      workspaceId: tab.workspaceId,
      database: tab.database,
      schema: jump.schema,
      table: jump.table,
      schemaDisplay: link.fk.refSchema.display,
      tableDisplay: link.fk.refTable.display,
      fkJump: jump.request,
      kind: "table",
    });
  };

  // The export reads the whole table again on this tab's session, under the filter that ran and in the sort that is shown.
  // The export runs SQL on the session, and a session on another database only browses: it is offered for the connection's own database.
  const canExport = tab.database === "" || tab.database === conn?.database;
  const openExportSheet = () => {
    if (!conn) return;
    const sortName = data.sort ? description?.columns[sortIndexOf(description, data.grid.columns[data.sort.col]) ?? -1]?.name.name : undefined;
    openExport({
      workspaceId: tab.workspaceId,
      name: tab.tableDisplay,
      engine: conn.engine,
      source: {
        kind: "session",
        sessionId: data.sessionId,
        sql: exportSql(conn.engine, tab, data.applied, sortName && data.sort ? { column: sortName, desc: data.sort.desc } : null),
      },
      schema: tab.schema,
      table: tab.table,
    });
  };

  const filterFailure: DbFailure | null = data.failure?.kind === "invalid_filter" ? data.failure : null;
  const otherFailure = data.failure && !filterFailure ? data.failure : null;
  const running = data.loading || data.phase === "opening";

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col" data-part="data-tab" data-phase={data.phase}>
      <div className="flex items-center gap-sm border-b border-border-subtle px-md py-sm" data-part="filter-bar">
        <span className="shrink-0 text-caption font-medium text-fg-muted select-none">WHERE</span>
        <div className="flex min-h-[var(--control-sm)] min-w-0 flex-1 items-center rounded-md border border-border-subtle bg-canvas-bg px-sm focus-within:border-[var(--focus-border)]">
          <CodeLine
            value={draft}
            onChange={setDraft}
            onSubmit={(text) => data.applyFilter(text)}
            suggestions={suggestions}
            placeholder={spec.workbench.filterPlaceholder}
            aria-label="WHERE filter"
            invalid={filterFailure !== null}
          />
          {draft !== "" ? (
            <Tooltip content="Clear the filter" side="bottom">
              <button
                type="button"
                aria-label="Clear the filter"
                className="kit-focus-ring ms-1 inline-flex shrink-0 rounded-xs p-0.5 text-icon-muted hover:bg-hover-wash"
                onClick={() => {
                  setDraft("");
                  if (data.applied !== "") data.applyFilter("");
                }}
              >
                <X className="size-[var(--icon-xs)]" strokeWidth={1.75} aria-hidden />
              </button>
            </Tooltip>
          ) : null}
        </div>
        <Button size="sm" variant="primary" disabled={data.phase !== "ready"} onClick={() => data.applyFilter(draft)}>
          Apply
        </Button>
        <RowCount description={description} data={data} note={spec.workbench.rowEstimateNote} />
        {canExport ? (
          <Button
            size="sm"
            variant="bordered"
            disabled={data.phase !== "ready" || data.sessionId === ""}
            icon={<Download className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
            onClick={openExportSheet}
          >
            Export…
          </Button>
        ) : null}
      </div>
      {filterFailure ? <Banner kind="danger" message={dbFailureText(filterFailure)} className="m-sm" /> : null}
      {otherFailure ? <Banner kind="danger" message={dbFailureText(otherFailure)} actionLabel="Retry" onAction={data.reload} className="m-sm" /> : null}
      {data.grid.error ? <ServerError error={data.grid.error} /> : null}
      <div className="relative flex min-h-0 flex-1 flex-col">
        {data.grid.columns.length > 0 && !data.grid.error ? (
          <ResultGrid
            key={data.grid.queryId}
            columns={data.grid.columns}
            rows={data.grid.rows}
            sort={data.sort}
            onSort={data.toggleSort}
            fkLinks={links}
            onJump={onJump}
            onOpenCell={(row, col) => {
              const packed = data.grid.rows[row];
              const cell = packed ? cellAt(packed, col) : undefined;
              const column = data.grid.columns[col];
              if (cell && column) setViewing({ row, col, cell, column });
            }}
            onNearEnd={data.loadMore}
            onExport={canExport ? openExportSheet : undefined}
            dialect={spec.workbench.sql}
            noBackslashEscapes={data.noBackslashEscapes}
            sqlTable={sqlTable}
            ariaLabel={`Rows of ${tab.tableDisplay}`}
          />
        ) : null}
        {running ? (
          <div
            className="absolute inset-0 flex items-center justify-center gap-sm bg-canvas-bg/60 text-small text-fg-muted"
            role="status"
            data-part="grid-loading"
          >
            <Spinner size="md" label="Loading rows" /> Loading rows…
          </div>
        ) : null}
        {!running && data.phase === "ready" && !data.failure && !data.grid.error && data.grid.rows.length === 0 ? (
          <p className="m-0 p-lg text-small text-fg-muted" data-part="grid-empty">
            {data.applied === "" ? "This table has no rows." : "No row matches the filter."}
          </p>
        ) : null}
      </div>
      <GridFooter data={data} canExport={canExport} />
      <CellViewer open={viewing} load={data.loadCell} onClose={() => setViewing(null)} />
    </div>
  );
}

function ServerError({ error }: { readonly error: { readonly code: string; readonly sqlState: string; readonly message: string } }) {
  return (
    <div role="alert" data-part="statement-error" className="m-sm flex flex-col gap-1 rounded-lg bg-tone-danger-bg p-md text-small text-tone-danger-fg">
      <span className="font-medium">
        The server refused the query{error.sqlState ? <span className="ms-1 font-mono text-code-small">({error.sqlState})</span> : null}
      </span>
      {error.message !== "" ? <ServerText text={error.message} mono max={2000} /> : null}
    </div>
  );
}

function RowCount({ description, data, note }: { readonly description: TableDescriptionVM | undefined; readonly data: TableData; readonly note: string }) {
  const { count } = data;
  if (count.kind === "done") {
    return (
      <span className="shrink-0 text-small text-fg kit-tabular" data-part="row-count" data-exact="true">
        {fmt(count.rows)} {count.rows === 1 ? "row" : "rows"}
      </span>
    );
  }
  if (count.kind === "counting") {
    return (
      <span className="inline-flex shrink-0 items-center gap-sm" data-part="row-count">
        <Loader2 className="size-[var(--icon-sm)] animate-spin text-icon-muted" strokeWidth={1.5} aria-hidden />
        <Button size="sm" variant="bordered" onClick={data.cancelCount}>
          Cancel count
        </Button>
      </span>
    );
  }
  const estimate = description && description.estimatedRows >= 0 && data.applied === "" ? description.estimatedRows : null;
  return (
    <span className="inline-flex shrink-0 items-center gap-sm" data-part="row-count" data-exact="false">
      {estimate !== null ? (
        <Tooltip content={note} side="bottom">
          <span className="text-small text-fg-muted kit-tabular" data-part="row-estimate">
            ≈ {fmt(estimate)} rows
          </span>
        </Tooltip>
      ) : null}
      <Button size="sm" variant="bordered" disabled={data.phase !== "ready"} onClick={data.countRows}>
        Count rows
      </Button>
      {count.kind === "failed" && count.message !== null ? (
        <Tooltip content={<ServerText text={count.message} max={400} />} side="bottom">
          <span role="alert" className="text-caption text-status-danger">
            Count failed
          </span>
        </Tooltip>
      ) : null}
    </span>
  );
}

function GridFooter({ data, canExport }: { readonly data: TableData; readonly canExport: boolean }) {
  const { grid } = data;
  return (
    <div className="flex items-center gap-sm border-t border-border-subtle px-md py-1.5 text-caption text-fg-muted" data-part="grid-footer">
      <span className="kit-tabular" data-part="loaded-count">
        {fmt(grid.rows.length)} {grid.rows.length === 1 ? "row" : "rows"} loaded
      </span>
      {data.loadingMore ? (
        <span className="inline-flex items-center gap-1" role="status">
          <Spinner size="xs" label="Loading more rows" /> Loading more…
        </span>
      ) : null}
      {grid.capped ? (
        <span data-part="row-cap" role="status" className="text-status-warning">
          Stopped at {fmt(ROW_CAP)} rows.{canExport ? " Export the result to get all of them." : ""}
        </span>
      ) : null}
    </div>
  );
}
