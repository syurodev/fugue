// The Data tab's engine (FUG-292): one session per table tab, the browse with its filter and sort, the pages that scroll in, the exact count,
// and the cells a page cut. A session runs one statement at a time, so every call that uses it waits for the one before; a newer browse
// asks the host to cancel the older one first, and a page that comes back for an older query is dropped.

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { classifyDbError, type DbFailure, type DbQueryActions, type FullCellVM, type TableDescriptionVM, useHostData } from "../../../data";
import { appendPage, emptyGrid, firstPage, type GridData, shouldLoadMore } from "../grid/pageStore";
import { type BrowseInput, browseRequest, nextSort, type SortState } from "./browseModel";
import type { TableTab } from "./tabs";

/** Rows of the first page, and of each page that scrolls in. */
export const FIRST_PAGE_ROWS = 500;
export const NEXT_PAGE_ROWS = 1000;

export type CountState =
  | { readonly kind: "idle" }
  | { readonly kind: "counting" }
  | { readonly kind: "done"; readonly rows: number }
  | { readonly kind: "failed"; readonly message: string | null };

export interface TableData {
  readonly phase: "opening" | "ready" | "failed";
  /** The tab's session, for what reads through it (the export); "" until it is open. */
  readonly sessionId: string;
  readonly grid: GridData;
  /** The condition that ran: what the filter bar shows after a run. */
  readonly applied: string;
  /** The session writes string literals without escaping a backslash (MySQL NO_BACKSLASH_ESCAPES). */
  readonly noBackslashEscapes: boolean;
  readonly sort: SortState | null;
  /** The first page is on its way. */
  readonly loading: boolean;
  readonly loadingMore: boolean;
  /** The call failed (not a statement the server refused: that is in `grid.error`). */
  readonly failure: DbFailure | null;
  readonly count: CountState;
  applyFilter(text: string): void;
  toggleSort(col: number): void;
  reload(): void;
  loadMore(lastVisibleRow: number): void;
  countRows(): void;
  cancelCount(): void;
  loadCell(row: number, col: number): Promise<FullCellVM>;
}

interface Run {
  readonly filter: string;
  readonly sort: SortState | null;
  readonly fk: boolean;
}

export function useTableData(tab: TableTab, description: TableDescriptionVM | undefined): TableData {
  const { databaseQuery: api } = useHostData();
  const [phase, setPhase] = useState<TableData["phase"]>("opening");
  const [sessionId, setSessionId] = useState("");
  const [grid, setGrid] = useState<GridData>(emptyGrid);
  const [applied, setApplied] = useState("");
  const [noBackslash, setNoBackslash] = useState(false);
  const [sort, setSort] = useState<SortState | null>(null);
  const [loading, setLoading] = useState(true);
  const [loadingMore, setLoadingMore] = useState(false);
  const [failure, setFailure] = useState<DbFailure | null>(null);
  const [count, setCount] = useState<CountState>({ kind: "idle" });

  const session = useRef<string | null>(null);
  const epoch = useRef(0);
  // The call that holds the session now; the next one waits for it.
  const pending = useRef<Promise<unknown>>(Promise.resolve());
  const latest = useRef({ description, grid, applied, sort, fk: tab.fkJump });
  latest.current = { description, grid, applied, sort, fk: latest.current.fk };
  const countAbort = useRef<AbortController | null>(null);
  const loadingMoreRef = useRef(false);
  const apiRef = useRef<DbQueryActions>(api);
  apiRef.current = api;

  const { workspaceId, connectionId, database, schema, table } = tab;
  const ref = useMemo(() => ({ workspaceId, connectionId, database, schema, table }), [workspaceId, connectionId, database, schema, table]);

  const browse = useCallback(
    async (run: Run) => {
      const mine = ++epoch.current;
      const sessionId = session.current;
      if (!sessionId) return;
      // A statement still running holds the session: stop it, and wait until it let go.
      const before = pending.current;
      void apiRef.current.cancel({ sessionId, workspaceId: ref.workspaceId }).catch(() => undefined);
      await before.catch(() => undefined);
      if (mine !== epoch.current) return;
      setLoading(true);
      setFailure(null);
      setLoadingMore(false);
      const input: BrowseInput = {
        sessionId,
        workspaceId: ref.workspaceId,
        schema: ref.schema,
        table: ref.table,
        filter: run.filter,
        sort: run.sort,
        columns: latest.current.grid.columns,
        description: latest.current.description,
        pageRows: FIRST_PAGE_ROWS,
        fkJump: run.fk ? (latest.current.fk ?? undefined) : undefined,
      };
      const call = apiRef.current.browse(browseRequest(input));
      pending.current = call;
      try {
        const res = await call;
        if (mine !== epoch.current) return;
        setGrid(firstPage(res.queryId, res.result));
        setApplied(res.appliedFilter);
        setNoBackslash(res.noBackslashEscapes);
        setSort(run.sort);
      } catch (error) {
        if (mine !== epoch.current) return;
        const failed = classifyDbError(error);
        setFailure(failed);
        // A filter the host refused changes nothing: the rows and the sort stay as they were.
        if (failed.kind !== "invalid_filter") setGrid(emptyGrid);
      } finally {
        if (mine === epoch.current) setLoading(false);
      }
    },
    [ref],
  );

  // The session lives as long as the tab: opened when it mounts, closed when it unmounts. A close that races an open still closes it.
  // biome-ignore lint/correctness/useExhaustiveDependencies: the tab's identity is the connection and the table; `browse` is stable for them
  useEffect(() => {
    let alive = true;
    setPhase("opening");
    apiRef.current.openSession(ref.connectionId, ref.workspaceId, ref.database).then(
      (id) => {
        if (!alive) {
          void apiRef.current.closeSession({ sessionId: id, workspaceId: ref.workspaceId }).catch(() => undefined);
          return;
        }
        session.current = id;
        setSessionId(id);
        setPhase("ready");
        void browse({ filter: "", sort: null, fk: latest.current.fk !== null });
      },
      (error: unknown) => {
        if (!alive) return;
        setPhase("failed");
        setLoading(false);
        setFailure(classifyDbError(error));
      },
    );
    return () => {
      alive = false;
      epoch.current++;
      countAbort.current?.abort();
      const id = session.current;
      session.current = null;
      if (id) void apiRef.current.closeSession({ sessionId: id, workspaceId: ref.workspaceId }).catch(() => undefined);
    };
  }, [ref.connectionId, ref.workspaceId, ref.schema, ref.table]);

  const applyFilter = useCallback(
    (text: string) => {
      setCount({ kind: "idle" });
      void browse({ filter: text, sort: latest.current.sort, fk: false });
    },
    [browse],
  );
  const toggleSort = useCallback(
    (col: number) => void browse({ filter: latest.current.applied, sort: nextSort(latest.current.sort, col), fk: false }),
    [browse],
  );
  const reload = useCallback(() => void browse({ filter: latest.current.applied, sort: latest.current.sort, fk: false }), [browse]);

  const loadMore = useCallback(
    (lastVisibleRow: number) => {
      const { grid: current } = latest.current;
      const sessionId = session.current;
      if (!sessionId || !shouldLoadMore(current, lastVisibleRow, false)) return;
      const mine = epoch.current;
      const queryId = current.queryId;
      // One page at a time: a scroll event that comes while a page is on its way changes nothing.
      if (loadingMoreRef.current) return;
      loadingMoreRef.current = true;
      setLoadingMore(true);
      const fetch = (async () => {
        await pending.current.catch(() => undefined);
        if (mine !== epoch.current) return;
        const page = apiRef.current.fetchPage({ sessionId, workspaceId: ref.workspaceId, queryId, pageRows: NEXT_PAGE_ROWS });
        pending.current = page;
        const result = await page;
        if (mine === epoch.current) setGrid((g) => appendPage(g, queryId, result));
      })();
      fetch
        .catch((error: unknown) => {
          if (mine === epoch.current) {
            setFailure(classifyDbError(error));
            setGrid((g) => ({ ...g, hasMore: false }));
          }
        })
        .finally(() => {
          loadingMoreRef.current = false;
          if (mine === epoch.current) setLoadingMore(false);
        });
    },
    [ref.workspaceId],
  );

  const countRows = useCallback(() => {
    const sessionId = session.current;
    if (!sessionId || countAbort.current) return;
    const ac = new AbortController();
    countAbort.current = ac;
    setCount({ kind: "counting" });
    apiRef.current
      .count({ sessionId, workspaceId: ref.workspaceId, schema: ref.schema, table: ref.table, filter: latest.current.applied }, ac.signal)
      .then(
        (res) => setCount(res.error ? { kind: "failed", message: res.error.code === "canceled" ? null : res.error.message } : { kind: "done", rows: res.rows }),
        () => setCount({ kind: "failed", message: null }),
      )
      .finally(() => {
        countAbort.current = null;
      });
  }, [ref.workspaceId, ref.schema, ref.table]);
  const cancelCount = useCallback(() => {
    countAbort.current?.abort();
    setCount({ kind: "idle" });
  }, []);

  const loadCell = useCallback(
    (row: number, column: number) => {
      const sessionId = session.current;
      if (!sessionId) return Promise.reject(new Error("no session"));
      return apiRef.current.fetchCell({ sessionId, workspaceId: ref.workspaceId, queryId: latest.current.grid.queryId, row, column });
    },
    [ref.workspaceId],
  );

  return {
    phase,
    sessionId,
    grid,
    applied,
    noBackslashEscapes: noBackslash,
    sort,
    loading,
    loadingMore,
    failure,
    count,
    applyFilter,
    toggleSort,
    reload,
    loadMore,
    countRows,
    cancelCount,
    loadCell,
  };
}
