// The Files rail's tree as plain rows (FUG-267). The sidebar draws a flat, virtualized list; everything that decides
// which rows exist (what is open, what is hidden, what is still loading) is here, so it is testable without a DOM.

import type { DirRead, DirRef, WorkspaceDirEntryVM } from "../../data";

/** The host lists at most this many entries of one directory; a full page is shown with a note. */
export const DIR_LIST_CAP = 1000;

export interface WorkspaceRef {
  readonly id: string;
  readonly name: string;
}

export interface RootInfo {
  readonly name: string;
  /** The root's absolute path: the path of a file outside the session's own root. */
  readonly path: string;
  readonly readOnly: boolean;
  readonly missing: boolean;
}

/** What is known of one workspace's roots. */
export type RootsRead = { readonly status: "loading" } | { readonly status: "failed" } | { readonly status: "ready"; readonly roots: readonly RootInfo[] };

interface EntryRow {
  readonly key: string;
  readonly depth: number;
  readonly workspaceId: string;
  readonly rootName: string;
  /** Root-relative, slash-separated. */
  readonly path: string;
  readonly name: string;
  readonly ignored: boolean;
  readonly open: boolean;
}

export type TreeRow =
  | { readonly kind: "workspace"; readonly key: string; readonly depth: 0; readonly workspaceId: string; readonly name: string; readonly open: boolean }
  | { readonly kind: "root"; readonly key: string; readonly depth: 1; readonly workspaceId: string; readonly root: RootInfo; readonly open: boolean }
  | (EntryRow & { readonly kind: "dir" })
  | (EntryRow & { readonly kind: "file" })
  | { readonly kind: "note"; readonly key: string; readonly depth: number; readonly tone: "muted" | "danger"; readonly text: string; readonly retry?: DirRef };

/** The view state that shapes the tree. */
export interface TreeView {
  /** Workspaces the user opened or closed; the selected workspace is open until the user closes it. */
  readonly workspaceOpen: Readonly<Record<string, boolean>>;
  /** Roots the user closed; a root is open otherwise. */
  readonly rootsClosed: ReadonlySet<string>;
  /** Directories the user opened, as `dirKey`s. */
  readonly dirsOpen: ReadonlySet<string>;
  readonly showIgnored: boolean;
}

export const workspaceKey = (workspaceId: string): string => `w|${workspaceId}`;
export const rootKey = (workspaceId: string, rootName: string): string => `r|${workspaceId}|${rootName}`;
export const dirKey = (workspaceId: string, rootName: string, path: string): string => `d|${workspaceId}|${rootName}|${path}`;
const fileKey = (workspaceId: string, rootName: string, path: string): string => `f|${workspaceId}|${rootName}|${path}`;

export function isWorkspaceOpen(view: TreeView, workspaceId: string, selectedWorkspaceId: string | undefined): boolean {
  return view.workspaceOpen[workspaceId] ?? workspaceId === selectedWorkspaceId;
}

/** Folders first, then files, each by name; the host already sorts by name, so this only groups. */
export function orderEntries(entries: readonly WorkspaceDirEntryVM[]): readonly WorkspaceDirEntryVM[] {
  return [...entries.filter((e) => e.kind === "dir"), ...entries.filter((e) => e.kind !== "dir")];
}

/** Whether an entry shows under the current view: an ignored entry is hidden unless the user asked for it. */
export const isEntryShown = (entry: WorkspaceDirEntryVM, showIgnored: boolean): boolean => showIgnored || !entry.ignored;

/** The open workspaces' roots, so the caller knows which workspaces to read. */
export function workspacesToRead(workspaces: readonly WorkspaceRef[], view: TreeView, selectedWorkspaceId: string | undefined): readonly string[] {
  return workspaces.filter((w) => isWorkspaceOpen(view, w.id, selectedWorkspaceId)).map((w) => w.id);
}

/** The directories that must be listed: the root of every open root, and every open directory under it. */
export function dirsToList(
  workspaces: readonly WorkspaceRef[],
  roots: Readonly<Record<string, RootsRead | undefined>>,
  view: TreeView,
  selectedWorkspaceId: string | undefined,
): readonly DirRef[] {
  const out: DirRef[] = [];
  for (const ws of workspaces) {
    const read = roots[ws.id];
    if (!isWorkspaceOpen(view, ws.id, selectedWorkspaceId) || read?.status !== "ready") continue;
    for (const root of read.roots) {
      if (root.missing || view.rootsClosed.has(rootKey(ws.id, root.name))) continue;
      out.push({ workspaceId: ws.id, rootName: root.name, path: "" });
      for (const key of view.dirsOpen) {
        const prefix = `d|${ws.id}|${root.name}|`;
        if (key.startsWith(prefix)) out.push({ workspaceId: ws.id, rootName: root.name, path: key.slice(prefix.length) });
      }
    }
  }
  return out;
}

export interface TreeInput {
  readonly workspaces: readonly WorkspaceRef[];
  readonly selectedWorkspaceId: string | undefined;
  readonly roots: Readonly<Record<string, RootsRead | undefined>>;
  /** The listings read so far, by `dirKey`. */
  readonly dirs: ReadonlyMap<string, DirRead>;
  readonly view: TreeView;
}

export function buildTreeRows(input: TreeInput): readonly TreeRow[] {
  const rows: TreeRow[] = [];
  for (const ws of input.workspaces) {
    const open = isWorkspaceOpen(input.view, ws.id, input.selectedWorkspaceId);
    rows.push({ kind: "workspace", key: workspaceKey(ws.id), depth: 0, workspaceId: ws.id, name: ws.name, open });
    if (open) rows.push(...rootRows(ws, input));
  }
  return rows;
}

function rootRows(ws: WorkspaceRef, input: TreeInput): TreeRow[] {
  const read = input.roots[ws.id];
  if (read === undefined || read.status === "loading") return [{ kind: "note", key: `n|${ws.id}|loading`, depth: 1, tone: "muted", text: "Loading roots…" }];
  if (read.status === "failed") return [{ kind: "note", key: `n|${ws.id}|failed`, depth: 1, tone: "danger", text: "Could not read this workspace." }];
  if (read.roots.length === 0) return [{ kind: "note", key: `n|${ws.id}|none`, depth: 1, tone: "muted", text: "No roots." }];
  const rows: TreeRow[] = [];
  for (const root of read.roots) {
    const open = !input.view.rootsClosed.has(rootKey(ws.id, root.name)) && !root.missing;
    rows.push({ kind: "root", key: rootKey(ws.id, root.name), depth: 1, workspaceId: ws.id, root, open });
    if (open) rows.push(...dirRows({ workspaceId: ws.id, rootName: root.name, path: "" }, 2, input));
  }
  return rows;
}

function dirRows(dir: DirRef, depth: number, input: TreeInput): TreeRow[] {
  const read = input.dirs.get(dirKey(dir.workspaceId, dir.rootName, dir.path));
  const noteKey = `n|${dirKey(dir.workspaceId, dir.rootName, dir.path)}`;
  if (read === undefined || (read.isLoading && read.entries === undefined))
    return [{ kind: "note", key: `${noteKey}|loading`, depth, tone: "muted", text: "Loading…" }];
  if (read.entries === undefined) return [{ kind: "note", key: `${noteKey}|failed`, depth, tone: "danger", text: "Could not read this folder.", retry: dir }];
  const shown = orderEntries(read.entries).filter((e) => isEntryShown(e, input.view.showIgnored));
  const rows: TreeRow[] = [];
  for (const entry of shown) {
    const path = dir.path === "" ? entry.name : `${dir.path}/${entry.name}`;
    if (entry.kind === "dir") {
      const open = input.view.dirsOpen.has(dirKey(dir.workspaceId, dir.rootName, path));
      rows.push({
        kind: "dir",
        key: dirKey(dir.workspaceId, dir.rootName, path),
        depth,
        workspaceId: dir.workspaceId,
        rootName: dir.rootName,
        path,
        name: entry.name,
        ignored: entry.ignored,
        open,
      });
      if (open) rows.push(...dirRows({ ...dir, path }, depth + 1, input));
    } else {
      rows.push({
        kind: "file",
        key: fileKey(dir.workspaceId, dir.rootName, path),
        depth,
        workspaceId: dir.workspaceId,
        rootName: dir.rootName,
        path,
        name: entry.name,
        ignored: entry.ignored,
        open: false,
      });
    }
  }
  if (shown.length === 0)
    rows.push({ kind: "note", key: `${noteKey}|empty`, depth, tone: "muted", text: read.entries.length > 0 ? "Only ignored entries." : "Empty." });
  if (read.entries.length >= DIR_LIST_CAP)
    rows.push({ kind: "note", key: `${noteKey}|cap`, depth, tone: "muted", text: `Showing the first ${DIR_LIST_CAP.toLocaleString("en-US")} entries.` });
  return rows;
}

/**
 * The path a File tab carries for a file of `rootName`. A file of the session's own root keeps its root-relative path,
 * which is what the transcript's references use, so opening the same file from the tree focuses the tab; a file of
 * another root carries its absolute path, which the host reads wherever the user can.
 */
export function tabPathFor(
  file: { readonly rootName: string; readonly path: string },
  sessionRootName: string | undefined,
  rootPath: string | undefined,
): string {
  if (file.rootName === sessionRootName || rootPath === undefined) return file.path;
  return `${rootPath.replace(/\/+$/, "")}/${file.path}`;
}
