import { useMemo } from "react";
import { useWorkItemDetails, useWorkItems } from "../../../data";
import { type SessionTasks, sessionTasksOf } from "./taskLinksModel";

/** How many of the workspace's most recently updated items are read for their links. */
export const SESSION_TASK_SCAN_LIMIT = 100;

/**
 * The items a session links. The host has no "items of this session" read yet, so
 * this hydrates the workspace's most recently updated items (the same detail cache
 * the Tasks list fills) and keeps the ones whose session link points here.
 */
export function useSessionTasks(sessionId: string, workspaceId: string): SessionTasks {
  const list = useWorkItems({ workspaceId: workspaceId || undefined });
  const ids = useMemo(
    () =>
      [...(list.data ?? [])]
        .filter((item) => item.archivedAtMs === null)
        .sort((a, b) => b.updatedAtMs - a.updatedAtMs)
        .slice(0, SESSION_TASK_SCAN_LIMIT)
        .map((item) => item.itemId),
    [list.data],
  );
  const details = useWorkItemDetails(ids);
  return useMemo(() => sessionTasksOf(details.values(), sessionId), [details, sessionId]);
}
