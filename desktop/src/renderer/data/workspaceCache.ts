// Which cached reads a workspace or preferences change makes stale. The host
// data layer calls these after every successful write and when the
// `workspaces` topic speaks, so the sidebar, the dialogs and the settings
// screen cannot drift apart.

import type { QueryClient } from "@tanstack/react-query";
import { queryKeys } from "./queryKeys";
import type { WorkspaceActions } from "./workspaceActions";

export function invalidateWorkspaces(queryClient: QueryClient): void {
  void queryClient.invalidateQueries({ queryKey: queryKeys.workspacesAll });
}

export function invalidatePreferences(queryClient: QueryClient): void {
  void queryClient.invalidateQueries({ queryKey: queryKeys.preferences });
}

/** The same actions, but every write that succeeds marks the workspace reads stale. */
export function withWorkspaceInvalidation(actions: WorkspaceActions, queryClient: QueryClient): WorkspaceActions {
  const settled = async <T>(call: Promise<T>): Promise<T> => {
    const result = await call;
    invalidateWorkspaces(queryClient);
    return result;
  };
  return {
    getDetail: actions.getDetail,
    getEffectiveConfig: actions.getEffectiveConfig,
    validateConfig: actions.validateConfig,
    createWorkspace: (name) => settled(actions.createWorkspace(name)),
    addRoot: (id, root, hash) => settled(actions.addRoot(id, root, hash)),
    removeRoot: (id, name, hash) => settled(actions.removeRoot(id, name, hash)),
    updateRoot: (id, input, hash) => settled(actions.updateRoot(id, input, hash)),
    renameWorkspace: (id, name, hash) => settled(actions.renameWorkspace(id, name, hash)),
    updateConfig: (id, toml, hash) => settled(actions.updateConfig(id, toml, hash)),
    patchConfig: (id, patches, hash) => settled(actions.patchConfig(id, patches, hash)),
    confirmConfig: (id, hash) => settled(actions.confirmConfig(id, hash)),
    rejectConfig: (id, hash) => settled(actions.rejectConfig(id, hash)),
    deleteWorkspace: (id, hash, name) => settled(actions.deleteWorkspace(id, hash, name)),
  };
}
