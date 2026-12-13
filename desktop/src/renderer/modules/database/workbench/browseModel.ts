// What the table workbench asks the host for (FUG-292): the sort cycle, the browse request, and the foreign key jump. Pure, so the requests are
// tested without a screen. The host takes the table and the column from its own catalog: the sort travels as an index into the
// described columns and a jump as the key's name with the key's values. No SQL identifier is ever built on this side.

import type { BrowseRequest, CellVM, DbEngineVM, FkJumpRequest, ResultColumnVM, TableDescriptionVM, TableForeignKeyVM } from "../../../data";
import { quoteIdent, tableSelectSql } from "../export/exportModel";

export interface SortState {
  /** Index of the result column. */
  readonly col: number;
  readonly desc: boolean;
}

/** A header click: ascending, then descending, then none. Another column starts ascending. */
export function nextSort(current: SortState | null, col: number): SortState | null {
  if (!current || current.col !== col) return { col, desc: false };
  return current.desc ? null : { col, desc: true };
}

/** The index of a result column among the table's described columns, or null when the table has no column of that name. */
export function sortIndexOf(table: TableDescriptionVM | undefined, column: ResultColumnVM | undefined): number | null {
  if (!table || !column) return null;
  const at = table.columns.findIndex((c) => c.name.name === column.name);
  return at < 0 ? null : at;
}

export interface BrowseInput {
  readonly sessionId: string;
  readonly workspaceId: string;
  readonly schema: string;
  readonly table: string;
  readonly filter: string;
  readonly sort: SortState | null;
  readonly columns: readonly ResultColumnVM[];
  readonly description: TableDescriptionVM | undefined;
  readonly pageRows: number;
  readonly fkJump?: FkJumpRequest | undefined;
}

/** The request of a browse. A sort on a column the catalog does not know is dropped rather than guessed. */
export function browseRequest(input: BrowseInput): BrowseRequest {
  const index = input.sort ? sortIndexOf(input.description, input.columns[input.sort.col]) : null;
  return {
    sessionId: input.sessionId,
    workspaceId: input.workspaceId,
    schema: input.schema,
    table: input.table,
    // A jump carries the key, not a filter: the host builds the condition.
    filter: input.fkJump ? "" : input.filter,
    sortColumn: index,
    sortDesc: index !== null && (input.sort?.desc ?? false),
    pageRows: input.pageRows,
    fkJump: input.fkJump,
  };
}

/** An outgoing foreign key and where its columns are in the result. */
export interface FkLink {
  readonly fk: TableForeignKeyVM;
  /** Result column index of each key column, in the key's order. */
  readonly columns: readonly number[];
}

/** The foreign keys of the table whose columns are all in the result, by the result column that carries each key column. */
export function fkLinksByColumn(table: TableDescriptionVM | undefined, columns: readonly ResultColumnVM[]): ReadonlyMap<number, FkLink> {
  const links = new Map<number, FkLink>();
  if (!table) return links;
  for (const fk of table.foreignKeys) {
    if (!fk.outgoing || fk.columns.length === 0) continue;
    const at = fk.columns.map((c) => columns.findIndex((r) => r.name === c.name));
    if (at.some((i) => i < 0)) continue;
    const link: FkLink = { fk, columns: at };
    for (const i of at) if (!links.has(i)) links.set(i, link);
  }
  return links;
}

/** The jump a click on a foreign key cell asks for: the target table and the request. Null when a key value is NULL or cut. */
export function fkJump(
  link: FkLink,
  row: readonly CellVM[],
  source: { readonly schema: string; readonly table: string },
): { readonly schema: string; readonly table: string; readonly request: FkJumpRequest } | null {
  const values = link.columns.map((i) => row[i]);
  if (values.some((v) => v === undefined || v.kind === "null" || v.truncated)) return null;
  return {
    schema: link.fk.refSchema.name,
    table: link.fk.refTable.name,
    request: { sourceSchema: source.schema, sourceTable: source.table, foreignKey: link.fk.name, values: values as readonly CellVM[] },
  };
}

/**
 * The one read statement an export runs again on the table tab's session: the whole table under the filter that is applied, in the sort
 * that is shown. The names are the catalog's exact names, quoted for the engine; the filter is the user's own condition, as typed.
 */
export function exportSql(
  engine: DbEngineVM,
  table: { readonly schema: string; readonly table: string },
  filter: string,
  sort: { readonly column: string; readonly desc: boolean } | null,
): string {
  let sql = tableSelectSql(engine, table.schema, table.table);
  // The newline ends a line comment the filter may end with, so it cannot swallow the closing parenthesis.
  if (filter.trim() !== "") sql += ` WHERE (${filter.trim()}\n)`;
  if (sort) sql += ` ORDER BY ${quoteIdent(engine, sort.column)}${sort.desc ? " DESC" : ""}`;
  return sql;
}
