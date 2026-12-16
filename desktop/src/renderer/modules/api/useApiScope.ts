// Which workspace and which root of it the API module works in (FUG-351): the workspace the slot was opened for, else the first one,
// and the first root the user may write to, since a collection is files under `.fugue/api/` in a root.

import { useWorkspaceDetail, useWorkspaces } from "../../data";
import { useApiView } from "./viewStore";

export interface ApiScope {
  readonly workspaceId: string;
  readonly workspaceName: string;
  /** "" while the roots are being read, or when the workspace has no root to write to. */
  readonly rootName: string;
  /** True once the roots were read and none is writable. */
  readonly noRoot: boolean;
  readonly isLoading: boolean;
}

export function useApiScope(): ApiScope {
  const stored = useApiView((s) => s.workspaceId);
  const workspaces = useWorkspaces();
  const workspaceId = stored !== "" ? stored : (workspaces.data?.[0]?.id ?? "");
  const detail = useWorkspaceDetail(workspaceId, workspaceId !== "");
  const root = detail.data?.roots.find((r) => r.access === "rw" && !r.missing);
  return {
    workspaceId,
    workspaceName: workspaces.data?.find((w) => w.id === workspaceId)?.name ?? "",
    rootName: root?.name ?? "",
    noRoot: detail.data !== undefined && root === undefined,
    isLoading: workspaces.isLoading || detail.isLoading,
  };
}
