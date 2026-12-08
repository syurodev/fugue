import { Bot, ChevronDown, ChevronRight, FolderGit2, FolderPlus, Plus } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import {
  Badge,
  Banner,
  Button,
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
  cn,
  EmptyState,
  IconButton,
  SidebarItem,
  SidebarSection,
  SidebarShell,
  Skeleton,
  TextField,
  Tooltip,
} from "../../kit";
import type { FrameDataStatus, WorkspaceTools } from "./frameData";
import { SessionTree } from "./SessionTree";
import { buildSessionList, CLOSED_PAGE_SIZE, sessionStatusLine } from "./sessionListModel";
import { buildSidebarTree } from "./sidebarTree";
import type { SessionItem, SessionStatus, WorkspaceItem } from "./types";
import { WorkspaceMemoryBadge } from "./WorkspaceMemoryBadge";
import { WorkspaceNewSessionButton } from "./WorkspaceNewSessionButton";

export interface SidebarProps {
  readonly workspaces: readonly WorkspaceItem[];
  readonly sessions: readonly SessionItem[];
  readonly activeSessionId?: string;
  /** Sessions open in a slot: they stay visible even when closed. */
  readonly pinnedSessionIds?: readonly string[];
  /** Workspaces whose Closed fold is open. */
  readonly foldOpenIds?: readonly string[];
  /** Sessions closed by an error that were opened once, so they may fold away. */
  readonly seenSessionIds?: readonly string[];
  readonly onToggleFold?: (workspaceId: string) => void;
  /** Branch and lead groups the user collapsed (FUG-230). */
  readonly collapsedIds?: readonly string[];
  readonly onToggleGroup?: (groupKey: string) => void;
  readonly status?: FrameDataStatus;
  readonly workspaceTools?: WorkspaceTools;
  /** `newSlot` is set when the user held Ctrl or Cmd: open the session beside the others. */
  readonly onSelectSession: (session: SessionItem, options: { readonly newSlot: boolean }) => void;
  readonly onNewSession: (workspaceId?: string) => void;
  /** Opens (or focuses) the workspace's Memory slot. */
  readonly onOpenMemory?: (workspace: WorkspaceItem) => void;
}

const STATUS_DOT: Record<SessionStatus, string> = {
  ready: "bg-status-success",
  running: "bg-status-info",
  needs_approval: "bg-status-warning",
  waiting: "bg-status-warning",
  failed: "bg-status-danger",
};

const NO_IDS: readonly string[] = [];

/** The clock for relative times, re-read each minute. */
function useNow(): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const id = window.setInterval(() => setNow(Date.now()), 60_000);
    return () => window.clearInterval(id);
  }, []);
  return now;
}

export function Sidebar({
  workspaces,
  sessions,
  activeSessionId,
  pinnedSessionIds = NO_IDS,
  foldOpenIds = NO_IDS,
  seenSessionIds = NO_IDS,
  onToggleFold,
  collapsedIds = NO_IDS,
  onToggleGroup,
  status,
  workspaceTools,
  onSelectSession,
  onNewSession,
  onOpenMemory,
}: SidebarProps) {
  const [query, setQuery] = useState("");
  // Pages of closed sessions shown per workspace; a run-long convenience that starts at one page.
  const [closedPages, setClosedPages] = useState<Record<string, number>>({});
  const now = useNow();
  const pinned = useMemo(() => new Set(activeSessionId ? [...pinnedSessionIds, activeSessionId] : pinnedSessionIds), [pinnedSessionIds, activeSessionId]);
  const seen = useMemo(() => new Set(seenSessionIds), [seenSessionIds]);
  const collapsed = useMemo(() => new Set(collapsedIds), [collapsedIds]);
  const [closedWorkspaces, setClosedWorkspaces] = useState<Record<string, boolean>>({});

  const normalizedQuery = query.trim().toLowerCase();

  const groupedWorkspaces = useMemo(() => {
    return workspaces
      .map((ws) => {
        const wsMatches =
          normalizedQuery.length > 0 && (ws.name.toLowerCase().includes(normalizedQuery) || (ws.branch ?? "").toLowerCase().includes(normalizedQuery));
        const inWorkspace = sessions.filter((s) => s.workspaceId === ws.id);
        const matched = inWorkspace.filter((s) => {
          if (!normalizedQuery || wsMatches) return true;
          return (
            s.title.toLowerCase().includes(normalizedQuery) ||
            (s.roleName ?? "").toLowerCase().includes(normalizedQuery) ||
            (s.branch ?? "").toLowerCase().includes(normalizedQuery) ||
            s.vendor.toLowerCase().includes(normalizedQuery) ||
            s.model.toLowerCase().includes(normalizedQuery) ||
            s.status.toLowerCase().includes(normalizedQuery)
          );
        });
        // A member that matches keeps its lead in the list, so it stays under it instead of standing alone.
        const leadIds = new Set(matched.map((s) => s.leadSessionId));
        const wsSessions = normalizedQuery && !wsMatches ? inWorkspace.filter((s) => matched.includes(s) || leadIds.has(s.id)) : matched;
        return { workspace: ws, sessions: wsSessions, matchesQuery: !normalizedQuery || wsMatches || wsSessions.length > 0 };
      })
      .filter((entry) => entry.matchesQuery);
  }, [workspaces, sessions, normalizedQuery]);

  const toggleWorkspace = (workspaceId: string) => {
    setClosedWorkspaces((prev) => ({ ...prev, [workspaceId]: !prev[workspaceId] }));
  };

  return (
    <SidebarShell
      ariaLabel="Workspaces and sessions"
      header={
        <>
          <span className="text-small font-medium text-fg select-none">Workspaces</span>
          <div className="flex items-center gap-0.5">
            {workspaceTools ? (
              <Tooltip content="New workspace" side="bottom">
                <IconButton
                  size="xs"
                  variant="ghost"
                  label="New workspace"
                  onClick={workspaceTools.onNewWorkspace}
                  icon={<FolderPlus className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
                />
              </Tooltip>
            ) : null}
            <Tooltip content="New session" side="bottom">
              <IconButton
                size="xs"
                variant="ghost"
                label="New session"
                onClick={() => onNewSession()}
                icon={<Plus className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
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
            icon={<Plus className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
            onClick={() => onNewSession()}
          >
            New session
          </Button>

          <TextField variant="search" aria-label="Filter workspaces and sessions" placeholder="Filter sessions..." value={query} onValueChange={setQuery} />
        </>
      }
    >
      {status?.loading ? (
        <SidebarSkeleton />
      ) : status?.error ? (
        <Banner
          kind="danger"
          message={`Could not read workspaces and sessions: ${status.error}`}
          actionLabel={status.onRetry ? "Retry" : undefined}
          onAction={status.onRetry}
        />
      ) : workspaces.length === 0 ? (
        <EmptyState
          testId="sidebar-no-workspaces"
          icon={<FolderGit2 className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />}
          title="No workspaces yet"
          description="Workspaces appear here once the host has one."
        />
      ) : groupedWorkspaces.length === 0 ? (
        <div className="flex flex-col items-center gap-3 px-3 py-6 text-center">
          <p className="text-small text-fg-muted">No matching workspaces or sessions.</p>
          {normalizedQuery ? (
            <Button size="sm" variant="ghost" onClick={() => setQuery("")}>
              Clear filter
            </Button>
          ) : null}
        </div>
      ) : (
        groupedWorkspaces.map(({ workspace, sessions: wsSessions }) => {
          const isOpen = normalizedQuery.length > 0 || !closedWorkspaces[workspace.id];
          return (
            <SidebarSection
              key={workspace.id}
              label={
                <button
                  type="button"
                  onClick={() => toggleWorkspace(workspace.id)}
                  aria-expanded={isOpen}
                  className="kit-focus-ring flex w-full min-w-0 cursor-pointer items-center gap-1 rounded-sm py-0.5 text-left text-fg hover:text-fg"
                >
                  {isOpen ? (
                    <ChevronDown className="size-[var(--icon-xs)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
                  ) : (
                    <ChevronRight className="size-[var(--icon-xs)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
                  )}
                  <FolderGit2 className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
                  <span className="truncate text-small font-medium text-fg">{workspace.name}</span>
                </button>
              }
              actions={
                <div className="group flex items-center gap-0.5">
                  {workspaceTools ? (
                    <WorkspaceMemoryBadge
                      workspace={workspace}
                      useUnverifiedMemoryCount={workspaceTools.useUnverifiedMemoryCount}
                      onOpen={() => onOpenMemory?.(workspace)}
                    />
                  ) : null}
                  {workspace.env && workspace.branch ? (
                    <Badge variant="env" env={workspace.env} className="max-w-[92px] truncate px-1.5 py-0 text-caption">
                      {workspace.branch}
                    </Badge>
                  ) : null}
                  <WorkspaceNewSessionButton workspace={workspace} useNewSessionBlock={workspaceTools?.useNewSessionBlock} onNewSession={onNewSession} />
                  {workspaceTools?.renderMenu(workspace, { onOpenMemory: () => onOpenMemory?.(workspace) })}
                </div>
              }
            >
              {isOpen ? (
                wsSessions.length === 0 ? (
                  <div className="px-2.5 py-1 text-caption text-fg-subtle">No sessions yet</div>
                ) : (
                  <WorkspaceSessions
                    workspaceName={workspace.name}
                    collapsed={collapsed}
                    onToggleGroup={(key) => onToggleGroup?.(key)}
                    sessions={wsSessions}
                    filtering={normalizedQuery.length > 0}
                    pinned={pinned}
                    seen={seen}
                    activeSessionId={activeSessionId}
                    expanded={foldOpenIds.includes(workspace.id)}
                    pages={closedPages[workspace.id] ?? 1}
                    now={now}
                    onToggleFold={() => onToggleFold?.(workspace.id)}
                    onShowMore={() => setClosedPages((prev) => ({ ...prev, [workspace.id]: (prev[workspace.id] ?? 1) + 1 }))}
                    onSelectSession={onSelectSession}
                  />
                )
              ) : null}
            </SidebarSection>
          );
        })
      )}
    </SidebarShell>
  );
}

interface WorkspaceSessionsProps {
  readonly workspaceName: string;
  readonly collapsed: ReadonlySet<string>;
  readonly onToggleGroup: (groupKey: string) => void;
  readonly sessions: readonly SessionItem[];
  readonly filtering: boolean;
  readonly pinned: ReadonlySet<string>;
  readonly seen: ReadonlySet<string>;
  readonly activeSessionId?: string;
  readonly expanded: boolean;
  readonly pages: number;
  readonly now: number;
  readonly onToggleFold: () => void;
  readonly onShowMore: () => void;
  readonly onSelectSession: SidebarProps["onSelectSession"];
}

/** Open sessions, then one `Closed · N` disclosure that pages in. All the choices are in `buildSessionList`. */
function WorkspaceSessions({
  workspaceName,
  collapsed,
  onToggleGroup,
  sessions,
  filtering,
  pinned,
  seen,
  activeSessionId,
  expanded,
  pages,
  now,
  onToggleFold,
  onShowMore,
  onSelectSession,
}: WorkspaceSessionsProps) {
  const list = buildSessionList({ sessions, filtering, pinnedIds: pinned, seenIds: seen, expanded, pages });
  const row = (session: SessionItem) => (
    <SessionRow key={session.id} session={session} selected={session.id === activeSessionId} now={now} onSelectSession={onSelectSession} />
  );
  const nodes = useMemo(() => buildSidebarTree(list.open), [list.open]);
  return (
    <>
      {nodes.length > 0 ? (
        <SessionTree
          label={`${workspaceName} sessions`}
          nodes={nodes}
          collapsed={collapsed}
          forceOpen={filtering}
          activeSessionId={activeSessionId}
          now={now}
          onToggleGroup={onToggleGroup}
          onSelectSession={onSelectSession}
        />
      ) : null}
      {list.hasFold ? (
        <Collapsible open={expanded} onOpenChange={onToggleFold} className="flex min-w-0 flex-col gap-0.5">
          <CollapsibleTrigger
            data-part="closed-fold"
            aria-label={`Closed sessions, ${list.closedCount}`}
            className="kit-focus-ring group/fold flex min-h-7 w-full min-w-0 cursor-pointer items-center gap-1.5 rounded-md px-2.5 text-left text-caption text-fg-muted transition-colors duration-[var(--duration-snappy)] hover:bg-hover-wash active:bg-pressed-wash"
          >
            <ChevronRight
              className="size-[var(--icon-xs)] shrink-0 text-icon-muted transition-transform duration-[var(--duration-snappy)] group-aria-expanded/fold:rotate-90"
              strokeWidth={1.5}
              aria-hidden
            />
            <span className="truncate">Closed · {list.closedCount}</span>
          </CollapsibleTrigger>
          <CollapsibleContent className="h-(--collapsible-panel-height) min-w-0 overflow-hidden transition-[height] duration-[var(--duration-smooth)] data-ending-style:h-0 data-starting-style:h-0">
            <div className="flex min-w-0 flex-col gap-0.5">
              {list.closed.map(row)}
              {list.remaining > 0 ? (
                <button
                  type="button"
                  data-part="closed-show-more"
                  onClick={onShowMore}
                  className="kit-focus-ring min-h-7 w-full cursor-pointer rounded-md px-2.5 text-left text-caption text-fg-muted transition-colors duration-[var(--duration-snappy)] hover:bg-hover-wash active:bg-pressed-wash"
                >
                  Show more
                  <span className="sr-only">
                    , {Math.min(CLOSED_PAGE_SIZE, list.remaining)} of {list.remaining} remaining
                  </span>
                </button>
              ) : null}
            </div>
          </CollapsibleContent>
        </Collapsible>
      ) : null}
    </>
  );
}

function SessionRow({
  session,
  selected,
  now,
  onSelectSession,
}: {
  readonly session: SessionItem;
  readonly selected: boolean;
  readonly now: number;
  readonly onSelectSession: SidebarProps["onSelectSession"];
}) {
  return (
    <SidebarItem
      selected={selected}
      onClick={(event) => onSelectSession(session, { newSlot: event.metaKey || event.ctrlKey })}
      icon={<Bot className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
      label={session.title}
      tooltip={session.title}
      secondary={
        <span className="flex min-w-0 items-center gap-1">
          <span className={cn("inline-block size-1.5 shrink-0 rounded-full", session.closed ? "bg-fg-subtle" : STATUS_DOT[session.status])} aria-hidden />
          <span className="min-w-0 truncate">{sessionStatusLine(session, now)}</span>
        </span>
      }
      trailing={
        session.pendingCount && session.pendingCount > 0 ? (
          <Badge variant="status" status="warning" className="px-1.5 py-0 text-caption">
            {session.pendingCount}
          </Badge>
        ) : null
      }
    />
  );
}

function SidebarSkeleton() {
  return (
    <div data-testid="sidebar-loading" role="status" aria-label="Loading workspaces and sessions" className="flex flex-col gap-3 py-1">
      {[0, 1].map((group) => (
        <div key={group} className="flex flex-col gap-1.5">
          <Skeleton className="h-4 w-28" />
          <Skeleton className="h-8 w-full" />
          <Skeleton className="h-8 w-full" />
        </div>
      ))}
    </div>
  );
}
