// The structure of one table for the workbench's tabs (FUG-292). The reads go through the query cache, so the Columns and DDL tabs share what the
// Data tab asked for, and a schema refresh or a database write (databaseCache) makes them stale.

import { useQuery } from "@tanstack/react-query";
import type { TableRef } from "./databaseQueryActions";
import { classifyDbError } from "./databaseTypes";
import { useHostData } from "./HostDataProvider";
import { queryKeys } from "./queryKeys";

export function useTableDescription(ref: TableRef) {
  const data = useHostData();
  const q = useQuery({
    queryKey: queryKeys.databaseTable(ref.connectionId, ref.database ?? "", ref.schema, ref.table, "description"),
    queryFn: () => data.databaseQuery.describeTable(ref),
    staleTime: 15_000,
    retry: false,
  });
  return { data: q.data, isLoading: q.isPending, error: q.error ? classifyDbError(q.error) : null, refetch: () => void q.refetch() };
}

/** The CREATE statement, read only when the DDL tab opens (`enabled`): the host asks the server again every time. */
export function useTableDdl(ref: TableRef, enabled: boolean) {
  const data = useHostData();
  const q = useQuery({
    queryKey: queryKeys.databaseTable(ref.connectionId, ref.database ?? "", ref.schema, ref.table, "ddl"),
    queryFn: () => data.databaseQuery.tableDdl(ref),
    enabled,
    staleTime: 0,
    retry: false,
  });
  return { data: q.data, isLoading: q.isFetching, error: q.error ? classifyDbError(q.error) : null, refetch: () => void q.refetch() };
}
