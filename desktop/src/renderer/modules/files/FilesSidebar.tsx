import { Eye, EyeOff, RefreshCw, Search } from "lucide-react";
import { type KeyboardEvent, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Button, IconButton, Kbd, SidebarShell, Tooltip, VirtualList } from "../../../kit";
import { type DirRead, useRefreshWorkspaceReads, useVendorSessions, useWorkspaceDirs, useWorkspaceRoots } from "../../data";
import {
  buildTreeRows,
  dirKey,
  dirsToList,
  isWorkspaceOpen,
  type RootInfo,
  type RootsRead,
  type TreeRow,
  tabPathFor,
  type WorkspaceRef,
  workspacesToRead,
} from "./filesModel";
import { type RowActions, TreeRowView } from "./TreeRowView";
import type { FilesSelection, OpenFileRequest } from "./types";
import { filesViewStore, useFilesView } from "./viewStore";

export interface FilesSidebarProps {
  readonly workspaces: readonly WorkspaceRef[];
  readonly selection: FilesSelection;
  readonly onOpenFile: (request: OpenFileRequest) => void;
  readonly onQuickOpen: () => void;
  /** The Quick open shortcut as the frame writes it for this platform. */
  readonly quickOpenShortcut: string;
}

const ROW_HEIGHT = 28;
const estimateRow = () => ROW_HEIGHT;
const rowKey = (row: TreeRow) => row.key;
const isNavigable = (row: TreeRow) => row.kind !== "note";

/**
 * The Files rail (file editor §3.1): one group per workspace, one lazily loaded tree per root. It is a flat,
 * virtualized list of rows: a tree can be as large as a repository, and one list lets one scroll area serve every
 * workspace. A folder is listed only once it is opened. Ignored entries are hidden unless the toggle shows them,
 * then dimmed.
 */
export function FilesSidebar({ workspaces, selection, onOpenFile, onQuickOpen, quickOpenShortcut }: FilesSidebarProps) {
  const view = useFilesView((s) => s);
  const refresh = useRefreshWorkspaceReads();
  const { data: sessions = [] } = useVendorSessions();
  const sessionRoot = sessions.find((s) => s.sessionId === selection.sessionId)?.rootName;

  const readIds = useMemo(() => workspacesToRead(workspaces, view, selection.workspaceId), [workspaces, view, selection.workspaceId]);
  const rootsRead = useWorkspaceRoots(readIds);
  const roots = useMemo(() => toRoots(rootsRead), [rootsRead]);
  const refs = useMemo(() => dirsToList(workspaces, roots, view, selection.workspaceId), [workspaces, roots, view, selection.workspaceId]);
  const reads = useWorkspaceDirs(refs);
  const dirs = useMemo(() => new Map<string, DirRead>(refs.map((r, i) => [dirKey(r.workspaceId, r.rootName, r.path), reads[i] as DirRead])), [refs, reads]);
  const rows = useMemo(
    () => buildTreeRows({ workspaces, selectedWorkspaceId: selection.workspaceId, roots, dirs, view }),
    [workspaces, selection.workspaceId, roots, dirs, view],
  );

  const canOpen = selection.sessionId !== undefined;
  const open = useCallback(
    (row: Extract<TreeRow, { kind: "file" }>, side: boolean) => {
      if (selection.sessionId === undefined) return;
      const rootPath =
        roots[row.workspaceId]?.status === "ready"
          ? (roots[row.workspaceId] as Extract<RootsRead, { status: "ready" }>).roots.find((r) => r.name === row.rootName)?.path
          : undefined;
      onOpenFile({ sessionId: selection.sessionId, workspaceId: row.workspaceId, path: tabPathFor(row, sessionRoot, rootPath), side });
    },
    [selection.sessionId, roots, sessionRoot, onOpenFile],
  );

  const nav = useTreeNavigation(rows, open, selection.workspaceId);
  const actions: RowActions = useMemo(
    () => ({ toggle: nav.toggle, open, retry: () => refresh(), onKeyDown: nav.onKeyDown, canOpen }),
    [nav.toggle, nav.onKeyDown, open, refresh, canOpen],
  );

  return (
    <SidebarShell
      ariaLabel="Files"
      scroll="virtual"
      header={
        <>
          <span className="text-small font-medium text-fg select-none">Files</span>
          <div className="flex items-center gap-0.5">
            <Tooltip content={view.showIgnored ? "Hide ignored files" : "Show ignored files"} side="bottom">
              <IconButton
                size="xs"
                variant="ghost"
                toggled={view.showIgnored}
                label={view.showIgnored ? "Hide ignored files" : "Show ignored files"}
                onClick={() => filesViewStore.getState().setShowIgnored(!view.showIgnored)}
                icon={
                  view.showIgnored ? (
                    <Eye className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />
                  ) : (
                    <EyeOff className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />
                  )
                }
              />
            </Tooltip>
            <Tooltip content="Refresh" side="bottom">
              <IconButton
                size="xs"
                variant="ghost"
                label="Refresh files"
                onClick={refresh}
                icon={<RefreshCw className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
              />
            </Tooltip>
          </div>
        </>
      }
      toolbar={
        <>
          <Button
            size="sm"
            variant="secondary"
            className="w-full justify-start"
            data-part="quick-open-button"
            icon={<Search className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
            onClick={onQuickOpen}
          >
            <span className="flex-1 text-left">Quick open</span>
            <Kbd>{quickOpenShortcut}</Kbd>
          </Button>
          {canOpen ? null : <p className="text-caption text-fg-subtle">Select a session to open files in its File slot.</p>}
        </>
      }
    >
      <div ref={nav.rootRef} className="flex min-h-0 flex-1 flex-col">
        {workspaces.length === 0 ? (
          <p className="px-3 py-4 text-small text-fg-muted">No workspaces yet.</p>
        ) : (
          <VirtualList
            role="tree"
            ariaLabel="Files"
            items={rows}
            layout="full"
            gapClassName=""
            innerClassName="px-1 py-1"
            getItemKey={rowKey}
            estimateSize={estimateRow}
            anchorRequest={nav.anchor}
            renderItem={(row) => <TreeRowView row={row} focused={row.key === nav.focusKey} actions={actions} />}
          />
        )}
      </div>
    </SidebarShell>
  );
}

function toRoots(read: Readonly<Record<string, ReturnType<typeof useWorkspaceRoots>[string]>>): Readonly<Record<string, RootsRead>> {
  return Object.fromEntries(
    Object.entries(read).map(([id, r]): [string, RootsRead] => [
      id,
      r.status === "ready"
        ? {
            status: "ready",
            roots: r.roots.map((root): RootInfo => ({ name: root.name, path: root.path, readOnly: root.access === "ro", missing: root.missing })),
          }
        : { status: r.status },
    ]),
  );
}

/** Roving focus and the tree keys: arrows, Home and End move, Right and Left open, close and climb, Enter and Space act. */
function useTreeNavigation(rows: readonly TreeRow[], open: RowActions["open"], selectedWorkspaceId: string | undefined) {
  const rootRef = useRef<HTMLDivElement>(null);
  const [focusKey, setFocusKey] = useState<string | undefined>(undefined);
  const [pending, setPending] = useState<string | undefined>(undefined);
  const [anchor, setAnchor] = useState<{ readonly key: string; readonly nonce: number } | undefined>(undefined);
  const navigable = useMemo(() => rows.filter(isNavigable), [rows]);
  const current = navigable.some((r) => r.key === focusKey) ? focusKey : navigable[0]?.key;

  // A row that is not drawn yet is scrolled to, then focused once it is.
  useEffect(() => {
    if (pending === undefined) return;
    const el = rootRef.current?.querySelector<HTMLElement>(`[data-row-key="${CSS.escape(pending)}"]`);
    if (!el) return;
    el.focus();
    setPending(undefined);
  });

  const moveTo = useCallback((row: TreeRow | undefined) => {
    if (!row) return;
    setFocusKey(row.key);
    setPending(row.key);
    setAnchor((a) => ({ key: row.key, nonce: (a?.nonce ?? 0) + 1 }));
  }, []);

  const toggle = useCallback(
    (row: Extract<TreeRow, { kind: "workspace" | "root" | "dir" }>) => {
      setFocusKey(row.key);
      const state = filesViewStore.getState();
      if (row.kind === "workspace") state.toggleWorkspace(row.workspaceId, isWorkspaceOpen(state, row.workspaceId, selectedWorkspaceId));
      else if (row.kind === "root") state.toggleRoot(row.workspaceId, row.root.name);
      else state.toggleDir(row.workspaceId, row.rootName, row.path);
    },
    [selectedWorkspaceId],
  );

  const onKeyDown = useCallback(
    (event: KeyboardEvent<HTMLElement>, row: TreeRow) => {
      if (event.nativeEvent.isComposing || row.kind === "note") return;
      const at = navigable.findIndex((r) => r.key === row.key);
      const expandable = row.kind === "workspace" || row.kind === "root" || row.kind === "dir";
      const handled = (fn: () => void) => {
        event.preventDefault();
        fn();
      };
      switch (event.key) {
        case "ArrowDown":
          return handled(() => moveTo(navigable[at + 1]));
        case "ArrowUp":
          return handled(() => moveTo(navigable[at - 1]));
        case "Home":
          return handled(() => moveTo(navigable[0]));
        case "End":
          return handled(() => moveTo(navigable.at(-1)));
        case "ArrowRight":
          return handled(() => (expandable && !row.open ? toggle(row) : row.kind !== "file" ? moveTo(navigable[at + 1]) : undefined));
        case "ArrowLeft":
          return handled(() => (expandable && row.open ? toggle(row) : moveTo(navigable.slice(0, at).findLast((r) => r.depth < row.depth))));
        case "Enter":
        case " ":
          return handled(() => (expandable ? toggle(row) : open(row, event.ctrlKey || event.metaKey || event.altKey)));
      }
    },
    [navigable, moveTo, toggle, open],
  );

  return { rootRef, focusKey: current, anchor, toggle, onKeyDown };
}
