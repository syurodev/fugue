// What the open nodes of the Database tree have read (FUG-291): one TanStack read per open node, by node key.

import { useQueries } from "@tanstack/react-query";
import { useMemo } from "react";
import { classifyDbError, type DbActions, queryKeys, useHostData } from "../../data";
import { useEngines } from "./engines";
import { type CatalogData, type CatalogRequest, type DbGroup, databaseRequests, type LoadState, objectRequests, requestsFor } from "./model/databaseTree";

function readCatalog(actions: DbActions, workspaceId: string, r: CatalogRequest): Promise<CatalogData> {
  switch (r.kind) {
    case "databases":
      return actions.listDatabases(r.conn.id, workspaceId).then((databases) => ({ databases }));
    case "schemas":
      return actions.listSchemas(r.conn.id, workspaceId, r.database);
    case "objects":
      return actions.listObjects(r.conn.id, workspaceId, r.database, r.schema);
  }
}

function useCatalogReads(requests: readonly CatalogRequest[], workspaceId: string) {
  const { database } = useHostData();
  return useQueries({
    queries: requests.map((r) => ({
      queryKey:
        r.kind === "databases"
          ? queryKeys.databaseCatalogDatabases(r.conn.id)
          : queryKeys.databaseCatalog(r.conn.id, r.database, r.kind === "objects" ? r.schema : ""),
      queryFn: () => readCatalog(database, workspaceId, r),
      staleTime: 30_000,
      retry: false,
    })),
  });
}

function toLoads(requests: readonly CatalogRequest[], reads: ReturnType<typeof useCatalogReads>): [string, LoadState<CatalogData>][] {
  return requests.map((r, i): [string, LoadState<CatalogData>] => {
    const q = reads[i];
    if (q?.data) return [r.key, { status: "ready", data: q.data }];
    if (q?.error) return [r.key, { status: "error", failure: classifyDbError(q.error) }];
    return [r.key, { status: "loading" }];
  });
}

/**
 * What the open nodes of the tree have read, by node key. Three phases: the schema lists of the open connections (and the database
 * lists of those saved with none), then the schema lists of their open databases, then the objects of the open schemas. A node that is closed is not read, and a failed read is a state of that
 * node alone, so one denied schema never fails the tree.
 */
export function useCatalogLoads(
  groups: readonly DbGroup[],
  expanded: ReadonlySet<string>,
  withheld: boolean,
  workspaceId: string,
): ReadonlyMap<string, LoadState<CatalogData>> {
  const engines = useEngines();
  const first = useMemo(() => requestsFor(groups, expanded, withheld, engines), [groups, expanded, withheld, engines]);
  const firstReads = useCatalogReads(first, workspaceId);
  const firstLoads = toLoads(first, firstReads);
  const phaseOne = new Map(firstLoads);
  const second = databaseRequests(groups, expanded, phaseOne, engines);
  const secondReads = useCatalogReads(second, workspaceId);
  const secondLoads = toLoads(second, secondReads);
  const phaseTwo = new Map([...firstLoads, ...secondLoads]);
  const third = objectRequests(groups, expanded, phaseTwo, engines);
  const thirdReads = useCatalogReads(third, workspaceId);
  return new Map([...phaseTwo, ...toLoads(third, thirdReads)]);
}
