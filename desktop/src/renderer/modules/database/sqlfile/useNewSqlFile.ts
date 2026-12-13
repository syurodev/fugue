// "New .sql file" from a connection of the tree (FUG-293): `queries/<connection>-<n>.sql` in the workspace, or in a folder the user picks with the
// folder dialog the app already has. The host makes the file and the folders above it, and never replaces one that exists. The tree has no
// slot, so the new file is handed to the slot that opens it.

import { useCallback } from "react";
import { type DbConnectionVM, useHostData, useWorkspaceDetail, WorkspaceFileError } from "../../../data";
import { databaseViewStore } from "../viewStore";
import { createQueryFile, DEFAULT_QUERY_FOLDER, fileStem, locateFolder, newFileFailureText, type RootRef } from "./newFile";

const isTaken = (error: unknown): boolean => error instanceof WorkspaceFileError && error.reason === "exists";
const reasonOf = (error: unknown): "outside" | "invalid" | "read_only" | "failed" => {
  if (!(error instanceof WorkspaceFileError)) return "failed";
  if (error.reason === "invalid") return "invalid";
  if (error.reason === "outside_root") return "outside";
  return error.reason === "read_only" ? "read_only" : "failed";
};

/** The folder dialog of the app, or undefined in a page that has none. */
function pickFolderBridge(): (() => Promise<string | null>) | undefined {
  const bridge = typeof window === "undefined" ? undefined : window.fugue;
  return bridge?.pickFolder ? () => bridge.pickFolder?.() ?? Promise.resolve(null) : undefined;
}

export interface NewSqlFile {
  /** Makes the file and asks a slot to open it. `choose` shows the folder dialog first. Resolves with a sentence when nothing was made. */
  (conn: DbConnectionVM, choose: boolean): Promise<string | null>;
}

export function useNewSqlFile(workspaceId: string): NewSqlFile {
  const data = useHostData();
  const detail = useWorkspaceDetail(workspaceId, workspaceId !== "");
  const roots: readonly RootRef[] = (detail.data?.roots ?? []).map((r) => ({ name: r.name, path: r.path, writable: r.access === "rw" && !r.missing }));
  return useCallback(
    async (conn, choose) => {
      let place: { readonly rootName: string; readonly folder: string } | null;
      if (choose) {
        const pick = pickFolderBridge();
        const picked = pick ? await pick() : null;
        if (picked === null) return null;
        place = locateFolder(roots, picked);
        if (!place) return newFileFailureText("outside");
      } else {
        const first = roots.find((r) => r.writable);
        place = first ? { rootName: first.name, folder: DEFAULT_QUERY_FOLDER } : null;
        if (!place) return newFileFailureText("no_root");
      }
      const where = place;
      const made = await createQueryFile(
        async (path) => {
          await data.workspaceFiles.editor.create({ workspaceId, rootName: where.rootName, path, content: "" });
        },
        { folder: where.folder, stem: fileStem(conn.name) },
        isTaken,
        reasonOf,
      );
      if (made.kind === "failed") return newFileFailureText(made.reason);
      databaseViewStore.getState().requestSqlFile({ workspaceId, rootName: where.rootName, path: made.path, connectionId: conn.id });
      return null;
    },
    [data, workspaceId, roots],
  );
}
