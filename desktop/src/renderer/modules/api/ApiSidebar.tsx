// The sidebar the frame shows while the API section is active (FUG-351, api-client.mdx §10): the environment bar, a search box and the
// tree of folders and requests. Opening a request puts its workbench in the API slot. This file owns the data and the dialogs; the
// rows are in ApiTreeRowView and the writes in useTreeActions.

import { Download, FolderPlus, Plus, X } from "lucide-react";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Button, IconButton, SidebarShell, TextField, Tooltip, VirtualList } from "../../../kit";
import { type ApiRequestSummaryVM, apiFailureText, useApiCollections, useApiEnvironments, useApiRequestUrls } from "../../data";
import { DeleteRequestDialog, MoveRequestDialog, NewFolderDialog } from "./ApiDialogs";
import { type ApiRowActions, ApiTreeRowView } from "./ApiTreeRowView";
import { BrokenFilesNotice } from "./BrokenFilesNotice";
import { EnvironmentBar } from "./EnvironmentBar";
import { ImportMenu } from "./ImportMenu";
import { type ApiTreeRow, buildRows, folderPaths, parentFolder, ROOT_FOLDER } from "./model/tree";
import { useApiScope } from "./useApiScope";
import { useApiTreeNav } from "./useApiTreeNav";
import { useTreeActions } from "./useTreeActions";
import { apiViewStore, useApiView } from "./viewStore";

const ROW_HEIGHT = 28;
const estimateRow = () => ROW_HEIGHT;
const rowKey = (row: ApiTreeRow) => row.key;
const NO_ROWS: readonly ApiTreeRow[] = [];
const NO_REQUESTS: readonly ApiRequestSummaryVM[] = [];
const requestKey = (path: string) => `request:${path}`;
const ICON = "size-[var(--icon-sm)] text-icon-muted";

type Dialog =
  | { readonly kind: "delete"; readonly request: ApiRequestSummaryVM }
  | { readonly kind: "move"; readonly request: ApiRequestSummaryVM }
  | { readonly kind: "folder"; readonly parent: string };

/** The row to focus once `key` is gone: the next row with the same parent, else the one before it, else the folder above. */
function neighbourOf(rows: readonly ApiTreeRow[], key: string): string | undefined {
  const at = rows.findIndex((r) => r.key === key);
  const row = rows[at];
  if (!row) return undefined;
  const parent = parentFolder(row.path);
  const sibling = rows.slice(at + 1).find((r) => parentFolder(r.path) === parent) ?? rows.slice(0, at).findLast((r) => parentFolder(r.path) === parent);
  return (sibling ?? rows.find((r) => r.kind === "folder" && r.path === parent))?.key;
}

export function ApiSidebar() {
  const scope = useApiScope();
  const expanded = useApiView((s) => s.expanded);
  const query = useApiView((s) => s.query);
  const draftFolders = useApiView((s) => s.draftFolders);
  const renaming = useApiView((s) => s.renaming);
  const selection = useApiView((s) => s.selection);
  const list = useApiCollections(scope.workspaceId, scope.rootName);
  const collection = list.data;
  const tree = useTreeActions(scope, collection);
  const environments = useApiEnvironments(scope.workspaceId, scope.rootName);
  const [dialog, setDialog] = useState<Dialog | null>(null);
  // A search reads the stored URL of every request that is not cached yet; the name matches show without waiting for them.
  const searching = query.trim() !== "";
  const { urls, pending: searchingUrls } = useApiRequestUrls(scope.workspaceId, scope.rootName, collection?.requests ?? NO_REQUESTS, searching);
  // Where the keyboard focus goes once the row it names is drawn: the row a rename, a move or a delete leaves behind.
  const [focusRow, setFocusRow] = useState<string | undefined>(undefined);
  const focusAfterDialog = useRef<string | undefined>(undefined);

  // The list is for this workspace; the slot opened for another one changes it.
  useEffect(() => {
    if (scope.workspaceId !== "") apiViewStore.getState().setWorkspace(scope.workspaceId);
  }, [scope.workspaceId]);

  // A folder the user made drops out of the drafts once the host lists it.
  useEffect(() => {
    if (collection) apiViewStore.getState().pruneDraftFolders(new Set(folderPaths(collection, new Set())));
  }, [collection]);

  const rows = useMemo(
    () => (collection ? buildRows({ collection, expanded, query, draftFolders, urls }) : NO_ROWS),
    [collection, expanded, query, draftFolders, urls],
  );
  const allFolders = useMemo(() => (collection ? folderPaths(collection, draftFolders) : []), [collection, draftFolders]);
  const positions = useMemo(() => {
    const out = new Map<string, { pos: number; size: number }>();
    const siblings = new Map<string, ApiTreeRow[]>();
    for (const row of rows) siblings.set(parentFolder(row.path), [...(siblings.get(parentFolder(row.path)) ?? []), row]);
    for (const group of siblings.values()) {
      for (const [i, row] of group.entries()) out.set(row.key, { pos: i + 1, size: group.length });
    }
    return out;
  }, [rows]);

  const openRequest = useCallback((row: Extract<ApiTreeRow, { kind: "request" }>) => apiViewStore.getState().select({ kind: "request", path: row.path }), []);
  const handlers = useMemo(
    () => ({
      activate: (row: ApiTreeRow) => (row.kind === "folder" ? apiViewStore.getState().toggle(row.path) : openRequest(row)),
      rename: (row: Extract<ApiTreeRow, { kind: "request" }>) => apiViewStore.getState().startRename(row.path),
      remove: (row: Extract<ApiTreeRow, { kind: "request" }>) => setDialog({ kind: "delete", request: row.request }),
    }),
    [openRequest],
  );
  const nav = useApiTreeNav(rows, handlers);
  const { moveTo } = nav;

  useEffect(() => {
    if (focusRow === undefined) return;
    const row = rows.find((r) => r.key === focusRow);
    if (!row) return;
    moveTo(row);
    setFocusRow(undefined);
  }, [focusRow, rows, moveTo]);

  /** New request goes into the folder the selected row is in, the root when nothing is selected. */
  const currentFolder = (): string => {
    if (selection?.kind !== "request") return ROOT_FOLDER;
    return parentFolder(selection.path);
  };

  const actions: ApiRowActions = useMemo(
    () => ({
      toggle: (row) => nav.toggle(row),
      open: openRequest,
      startRename: (row) => apiViewStore.getState().startRename(row.path),
      commitRename: (row, name, refocus) => {
        void tree.rename(row.request, name).then((path) => {
          if (refocus) setFocusRow(requestKey(path));
        });
      },
      cancelRename: (row) => {
        apiViewStore.getState().stopRename();
        setFocusRow(requestKey(row.path));
      },
      duplicate: (row) => tree.duplicate(row.request),
      move: (row) => setDialog({ kind: "move", request: row.request }),
      remove: (row) => setDialog({ kind: "delete", request: row.request }),
      newRequestIn: (folder) => tree.createRequest(folder),
      newFolderIn: (folder) => setDialog({ kind: "folder", parent: folder }),
      onKeyDown: nav.onKeyDown,
      selectedPath: selection?.kind === "request" ? selection.path : undefined,
      renamingPath: renaming,
      positions,
    }),
    [nav.toggle, nav.onKeyDown, openRequest, tree, selection, renaming, positions],
  );

  /** Closes the dialog and puts the focus on the row it left behind: the one a success named, else the row it was opened from. */
  const closeDialog = (origin: string) => {
    setDialog(null);
    setFocusRow(focusAfterDialog.current ?? origin);
    focusAfterDialog.current = undefined;
  };

  const siblingsOf = (parent: string): ReadonlySet<string> =>
    new Set(allFolders.filter((f) => parentFolder(f) === parent).map((f) => f.slice(f.lastIndexOf("/") + 1).toLowerCase()));
  const disabled = scope.rootName === "";

  return (
    <SidebarShell
      ariaLabel="API client"
      scroll="virtual"
      header={
        <>
          <span className="text-small font-medium text-fg select-none">API client</span>
          <div className="flex items-center gap-xxs">
            <Tooltip content="New request" side="bottom">
              <IconButton
                size="xs"
                variant="ghost"
                label="New request"
                disabled={disabled}
                onClick={() => tree.createRequest(currentFolder())}
                icon={<Plus className={ICON} strokeWidth={1.5} aria-hidden />}
              />
            </Tooltip>
            <Tooltip content="New folder" side="bottom">
              <IconButton
                size="xs"
                variant="ghost"
                label="New folder"
                disabled={disabled}
                onClick={() => setDialog({ kind: "folder", parent: currentFolder() })}
                icon={<FolderPlus className={ICON} strokeWidth={1.5} aria-hidden />}
              />
            </Tooltip>
            <ImportMenu
              trigger={
                <IconButton size="xs" variant="ghost" label="Import" disabled={disabled} icon={<Download className={ICON} strokeWidth={1.5} aria-hidden />} />
              }
            />
          </div>
        </>
      }
      toolbar={
        <>
          <EnvironmentBar scope={scope} onFailure={tree.report} onSuccess={tree.clearNotice} />
          <TextField
            variant="search"
            ariaLabel="Search requests"
            placeholder="Search requests"
            value={query}
            onValueChange={(v) => apiViewStore.getState().setQuery(v)}
          />
          {searchingUrls ? (
            <p role="status" className="m-0 text-caption text-fg-muted">
              Searching URLs…
            </p>
          ) : null}
          {tree.notice ? (
            <div className="flex items-start justify-between gap-xs">
              <p role="alert" className="m-0 min-w-0 text-caption text-status-danger">
                {tree.notice}
              </p>
              <IconButton
                size="xs"
                variant="ghost"
                label="Dismiss"
                onClick={tree.clearNotice}
                icon={<X className="size-[var(--icon-xs)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
              />
            </div>
          ) : null}
          <BrokenFilesNotice
            requests={collection?.brokenFiles ?? []}
            environments={environments.data?.brokenFiles ?? []}
            duplicateIds={collection?.duplicateIds ?? []}
          />
        </>
      }
    >
      <div ref={nav.rootRef} className="flex min-h-0 flex-1 flex-col">
        {scope.isLoading || list.isLoading ? (
          <p className="px-3 py-4 text-small text-fg-muted">Loading requests…</p>
        ) : scope.noRoot ? (
          <p className="m-0 px-3 py-4 text-small text-fg-muted">This workspace has no folder Fugue may write to, so it has no API collection.</p>
        ) : list.error ? (
          <div className="flex flex-col items-start gap-sm px-3 py-4">
            <p className="m-0 text-small text-status-danger">{apiFailureText(list.error)}</p>
            <Button size="xs" variant="bordered" onClick={list.refetch}>
              Retry
            </Button>
          </div>
        ) : rows.length === 0 ? (
          <p className="m-0 px-3 py-4 text-small text-fg-muted">{query.trim() === "" ? "No requests yet." : "No request matches the search."}</p>
        ) : (
          <VirtualList
            role="tree"
            ariaLabel="Requests"
            items={rows}
            layout="full"
            gapClassName=""
            innerClassName="ps-lg pe-[calc(var(--spacing-lg)-var(--scrollbar-size))] py-1"
            getItemKey={rowKey}
            estimateSize={estimateRow}
            anchorRequest={nav.anchor}
            renderItem={(row) => <ApiTreeRowView row={row} focused={row.key === nav.focusKey} actions={actions} />}
          />
        )}
      </div>
      {dialog?.kind === "delete" ? (
        <DeleteRequestDialog
          request={dialog.request}
          onDelete={async () => {
            const next = neighbourOf(rows, requestKey(dialog.request.path));
            const problem = await tree.remove(dialog.request);
            if (problem === null) focusAfterDialog.current = next;
            return problem;
          }}
          onClose={() => closeDialog(requestKey(dialog.request.path))}
        />
      ) : null}
      {dialog?.kind === "move" ? (
        <MoveRequestDialog
          request={dialog.request}
          folders={allFolders}
          onMove={async (folder) => {
            const { problem, path } = await tree.move(dialog.request, folder);
            if (problem === null) focusAfterDialog.current = requestKey(path);
            return problem;
          }}
          onClose={() => closeDialog(requestKey(dialog.request.path))}
        />
      ) : null}
      {dialog?.kind === "folder" ? (
        <NewFolderDialog
          parent={dialog.parent}
          siblings={siblingsOf(dialog.parent)}
          onCreate={(name) => {
            apiViewStore.getState().addDraftFolder(`${dialog.parent}/${name}`);
            setDialog(null);
          }}
          onClose={() => setDialog(null)}
        />
      ) : null}
    </SidebarShell>
  );
}
