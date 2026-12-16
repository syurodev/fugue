// The writes of the collection tree (FUG-351): new request, rename, duplicate, move and delete. Each goes through the host's file
// RPCs with the stamp it read the list with, so a file edited by hand since is not overwritten (the host answers a conflict and the
// list is read again). Used by the sidebar and by the slot's empty state.

import { useMemo, useState } from "react";
import { type ApiCollectionVM, type ApiFailure, type ApiRequestSummaryVM, apiFailureText, useApiCall } from "../../data";
import { copyName, DEFAULT_REQUEST_NAME, parentFolder, uniqueRequestPath } from "./model/tree";
import type { ApiScope } from "./useApiScope";
import { apiViewStore } from "./viewStore";

const basename = (path: string) => path.slice(path.lastIndexOf("/") + 1);

/** Where a request goes when it is moved: its own file name, or a free one when the folder already has it. */
export function movedPath(request: ApiRequestSummaryVM, folder: string, taken: ReadonlySet<string>): string {
  const same = `${folder}/${basename(request.path)}`;
  return taken.has(same) ? uniqueRequestPath(folder, request.name, taken) : same;
}

export interface TreeActions {
  readonly notice: string | null;
  readonly clearNotice: () => void;
  readonly busy: boolean;
  /** Makes "New request" in the folder, opens it and starts its rename. */
  readonly createRequest: (folder: string) => void;
  readonly rename: (request: ApiRequestSummaryVM, name: string) => void;
  readonly duplicate: (request: ApiRequestSummaryVM) => void;
  /** The two calls a dialog waits for: they resolve with the sentence to show in the dialog, or null when it worked. */
  readonly move: (request: ApiRequestSummaryVM, folder: string) => Promise<string | null>;
  readonly remove: (request: ApiRequestSummaryVM) => Promise<string | null>;
}

export function useTreeActions(scope: ApiScope, collection: ApiCollectionVM | undefined): TreeActions {
  const { workspaceId, rootName } = scope;
  const [notice, setNotice] = useState<string | null>(null);
  const taken = useMemo(() => new Set(collection?.requests.map((r) => r.path) ?? []), [collection]);
  const namesIn = (folder: string) => new Set((collection?.requests ?? []).filter((r) => parentFolder(r.path) === folder).map((r) => r.name));

  const create = useApiCall((actions, input: { readonly path: string }) => actions.createRequest(workspaceId, rootName, input.path, DEFAULT_REQUEST_NAME));
  const renameCall = useApiCall((actions, input: { readonly request: ApiRequestSummaryVM; readonly name: string; readonly toPath: string }) =>
    actions.rename(workspaceId, rootName, input.request, input.name, input.toPath),
  );
  const duplicateCall = useApiCall((actions, input: { readonly request: ApiRequestSummaryVM; readonly name: string; readonly toPath: string }) =>
    actions.duplicate(workspaceId, rootName, input.request, input.name, input.toPath),
  );
  const moveCall = useApiCall((actions, input: { readonly request: ApiRequestSummaryVM; readonly toPath: string }) =>
    actions.move(workspaceId, rootName, input.request, input.toPath),
  );
  const removeCall = useApiCall((actions, request: ApiRequestSummaryVM) => actions.remove(workspaceId, rootName, request));

  const fail = (error: unknown) => setNotice(apiFailureText(error as ApiFailure));
  const view = () => apiViewStore.getState();

  return {
    notice,
    clearNotice: () => setNotice(null),
    busy: create.isPending || renameCall.isPending || duplicateCall.isPending || moveCall.isPending || removeCall.isPending,
    createRequest: (folder) => {
      setNotice(null);
      create
        .run({ path: uniqueRequestPath(folder, DEFAULT_REQUEST_NAME, taken) })
        .then((made) => {
          view().open(folder);
          view().select({ kind: "request", path: made.path });
          view().startRename(made.path);
        })
        .catch(fail);
    },
    rename: (request, name) => {
      const trimmed = name.trim();
      view().stopRename();
      if (trimmed === "" || trimmed === request.name) return;
      setNotice(null);
      const toPath = uniqueRequestPath(parentFolder(request.path), trimmed, taken, request.path);
      renameCall
        .run({ request, name: trimmed, toPath })
        .then((renamed) => view().followRequest(request.path, renamed.path))
        .catch(fail);
    },
    duplicate: (request) => {
      setNotice(null);
      const folder = parentFolder(request.path);
      const name = copyName(request.name, namesIn(folder));
      duplicateCall
        .run({ request, name, toPath: uniqueRequestPath(folder, name, taken) })
        .then((copy) => view().select({ kind: "request", path: copy.path }))
        .catch(fail);
    },
    move: async (request, folder) => {
      try {
        const moved = await moveCall.run({ request, toPath: movedPath(request, folder, taken) });
        view().open(folder);
        view().followRequest(request.path, moved.path);
        return null;
      } catch (error) {
        return apiFailureText(error as ApiFailure);
      }
    },
    remove: async (request) => {
      try {
        await removeCall.run(request);
        const selected = view().selection;
        if (selected?.kind === "request" && selected.path === request.path) view().select(null);
        return null;
      } catch (error) {
        return apiFailureText(error as ApiFailure);
      }
    },
  };
}
