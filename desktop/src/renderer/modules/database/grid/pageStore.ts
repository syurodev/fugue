// The rows a result grid holds (FUG-292), as pure transitions: a first page replaces everything, a later page is appended, and the table
// workbench stops at 50,000 rows and says so. Pages are keyed by the query that produced them: a page of an older query (a sort or a
// filter changed while it was on its way) is dropped, so rows of two queries never mix. Rows are never changed after they are made, so a
// row's component can be memoized on its identity.

import type { ResultColumnVM, ResultVM, StatementErrorVM } from "../../../data";
import { type PackedRow, packRows } from "./packedRow";

/** The most rows the Data tab loads. Past it the user is told to export (FUG-306). */
export const ROW_CAP = 50_000;

export type GridRow = PackedRow;

export interface GridData {
  /** The query the rows belong to; "" before the first page. */
  readonly queryId: string;
  readonly columns: readonly ResultColumnVM[];
  readonly rows: readonly GridRow[];
  /** The server has more rows to FetchPage. False once the cap is reached. */
  readonly hasMore: boolean;
  /** The result was cut at the cap while more rows exist. */
  readonly capped: boolean;
  readonly error: StatementErrorVM | null;
}

export const emptyGrid: GridData = { queryId: "", columns: [], rows: [], hasMore: false, capped: false, error: null };

function limited(rows: readonly GridRow[], hasMore: boolean, cap: number): Pick<GridData, "rows" | "hasMore" | "capped"> {
  if (rows.length > cap) return { rows: rows.slice(0, cap), hasMore: false, capped: true };
  if (rows.length === cap && hasMore) return { rows, hasMore: false, capped: true };
  return { rows, hasMore, capped: false };
}

/** The first page of a query replaces what the grid held. */
export function firstPage(queryId: string, page: ResultVM, cap: number = ROW_CAP): GridData {
  if (page.error) return { ...emptyGrid, queryId, columns: page.columns, error: page.error };
  return { queryId, columns: page.columns, error: null, ...limited(packRows(page.rows), page.hasMore, cap) };
}

/** A later page of the same query is appended; a page of another query, or one after the cap, changes nothing. */
export function appendPage(data: GridData, queryId: string, page: ResultVM, cap: number = ROW_CAP): GridData {
  if (queryId !== data.queryId || !data.hasMore) return data;
  if (page.error) return { ...data, hasMore: false, error: page.error };
  return { ...data, ...limited([...data.rows, ...packRows(page.rows)], page.hasMore, cap) };
}

/** True when scrolling to `lastVisible` should load the next page: the end is near and there is more. */
export function shouldLoadMore(data: GridData, lastVisible: number, loading: boolean, lookahead = 100): boolean {
  return data.hasMore && !loading && data.queryId !== "" && lastVisible >= data.rows.length - lookahead;
}
