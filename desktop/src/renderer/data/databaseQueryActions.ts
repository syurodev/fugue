// Reads and calls of the table workbench (fugue.database.v1, FUG-292): the structure of a table, a session per table tab, the browse of
// a table, the exact count, the paging of a result and the cells a page cut. Every call is classified into a DbFailure and every
// answer is mapped to a view model, so a view never sees a proto message. A statement the server refused is a result with an
// `error`, not a failure: the grid shows it where the rows would be.

import type { Client } from "@connectrpc/connect";
import type { DatabaseService, DbCatalogWarning } from "../../gen/fugue/database/v1/database_pb";
import { cellToProto, ddlFromProto, fullCellFromProto, resultFromProto, statementErrorFromProto, tableFromProto } from "./databaseQueryMappers";
import type { BrowseRequest, BrowseVM, CountVM, FullCellVM, ResultVM, TableDdlVM, TableDescriptionVM } from "./databaseQueryTypes";
import { classifyDbError, DbFailure, type DbWarningVM } from "./databaseTypes";

const warningsFrom = (list: readonly DbCatalogWarning[]): DbWarningVM[] => list.map((w) => ({ code: w.code, schema: w.schema, object: w.object }));

/** The scope of one table of one connection. `database` names another database of a connection saved with none; absent, the host reads the connection's own. */
export interface TableRef {
  readonly connectionId: string;
  readonly database?: string;
  readonly workspaceId: string;
  readonly schema: string;
  readonly table: string;
}

export interface SessionRef {
  readonly sessionId: string;
  readonly workspaceId: string;
}

export interface DbQueryActions {
  describeTable(ref: TableRef): Promise<TableDescriptionVM>;
  tableDdl(ref: TableRef): Promise<TableDdlVM>;
  /** Opens the session of a table tab: one dedicated connection that the tab owns until it closes it. `database` binds it to another database of the connection. */
  openSession(connectionId: string, workspaceId: string, database?: string): Promise<string>;
  closeSession(ref: SessionRef): Promise<void>;
  /** Reads a table's first page, with a filter and a sort. The cursor it opens is the session's one: a new browse replaces it. */
  browse(request: BrowseRequest, signal?: AbortSignal): Promise<BrowseVM>;
  /** The exact row count under a filter; it runs beside the cursor and `cancel` stops it. */
  count(ref: SessionRef & { readonly schema: string; readonly table: string; readonly filter: string }, signal?: AbortSignal): Promise<CountVM>;
  fetchPage(ref: SessionRef & { readonly queryId: string; readonly pageRows: number }, signal?: AbortSignal): Promise<ResultVM>;
  /** A cell a page cut, read whole (up to 16 MiB). */
  /** `resultIndex` is the result of the run the cell is in (a SQL file runs several statements); the table workbench has one, at 0. */
  fetchCell(ref: SessionRef & { readonly queryId: string; readonly row: number; readonly column: number; readonly resultIndex?: number }): Promise<FullCellVM>;
  /** Stops the statement the session runs, or its count; false when it ran nothing. */
  cancel(ref: SessionRef): Promise<boolean>;
}

async function plain<T>(call: () => Promise<T>): Promise<T> {
  try {
    return await call();
  } catch (error) {
    throw classifyDbError(error);
  }
}

export function createDatabaseQueryActions(client: Client<typeof DatabaseService>): DbQueryActions {
  const opts = (signal: AbortSignal | undefined) => (signal ? { signal } : undefined);
  return {
    describeTable: (ref) =>
      plain(async () => {
        const res = await client.describeTable({
          id: ref.connectionId,
          workspaceId: ref.workspaceId,
          database: ref.database ?? "",
          schema: ref.schema,
          table: ref.table,
        });
        return tableFromProto(res, warningsFrom(res.warnings));
      }),
    tableDdl: (ref) =>
      plain(async () => {
        const res = await client.tableDdl({
          id: ref.connectionId,
          workspaceId: ref.workspaceId,
          database: ref.database ?? "",
          schema: ref.schema,
          table: ref.table,
        });
        return ddlFromProto(res, warningsFrom(res.warnings));
      }),
    openSession: (connectionId, workspaceId, database = "") =>
      plain(async () => {
        const res = await client.openSession({ connectionId, workspaceId, database });
        if (res.sessionId === "") throw new DbFailure("failed");
        return res.sessionId;
      }),
    closeSession: (ref) =>
      plain(async () => {
        await client.closeSession({ sessionId: ref.sessionId, workspaceId: ref.workspaceId });
      }),
    browse: (r, signal) =>
      plain(async () => {
        const res = await client.browseTable(
          {
            sessionId: r.sessionId,
            workspaceId: r.workspaceId,
            schema: r.schema,
            table: r.table,
            filter: r.filter,
            ...(r.sortColumn === null ? {} : { sortColumnIndex: r.sortColumn }),
            sortDesc: r.sortDesc,
            pageRows: r.pageRows,
            ...(r.fkJump
              ? {
                  fkJump: {
                    sourceSchema: r.fkJump.sourceSchema,
                    sourceTable: r.fkJump.sourceTable,
                    foreignKey: r.fkJump.foreignKey,
                    values: r.fkJump.values.map(cellToProto),
                  },
                }
              : {}),
          },
          opts(signal),
        );
        return { queryId: res.queryId, result: resultFromProto(res.result), appliedFilter: res.appliedFilter, noBackslashEscapes: res.noBackslashEscapes };
      }),
    count: (ref, signal) =>
      plain(async () => {
        const res = await client.countRows(
          { sessionId: ref.sessionId, workspaceId: ref.workspaceId, schema: ref.schema, table: ref.table, filter: ref.filter },
          opts(signal),
        );
        return { rows: Number(res.rows), error: statementErrorFromProto(res.error) };
      }),
    fetchPage: (ref, signal) =>
      plain(async () => {
        const res = await client.fetchPage(
          { sessionId: ref.sessionId, workspaceId: ref.workspaceId, queryId: ref.queryId, pageRows: ref.pageRows },
          opts(signal),
        );
        return resultFromProto(res.result);
      }),
    fetchCell: (ref) =>
      plain(async () => {
        const res = await client.fetchCell({
          sessionId: ref.sessionId,
          workspaceId: ref.workspaceId,
          queryId: ref.queryId,
          resultIndex: ref.resultIndex ?? 0,
          row: BigInt(ref.row),
          column: ref.column,
        });
        return fullCellFromProto(res);
      }),
    cancel: (ref) => plain(async () => (await client.cancelQuery({ sessionId: ref.sessionId, workspaceId: ref.workspaceId })).canceled),
  };
}
