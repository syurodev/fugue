import { Bot, ChevronDown, ChevronRight, FolderGit2, FolderPlus, PanelLeftClose, Plus } from "lucide-react";
import { useMemo, useState } from "react";
import { Badge, Banner, Button, cn, EmptyState, IconButton, SidebarItem, SidebarSection, SidebarShell, Skeleton, TextField, Tooltip } from "../../kit";
import type { FrameDataStatus, WorkspaceTools } from "./frameData";
import type { SessionItem, SessionStatus, WorkspaceItem } from "./types";

export interface SidebarProps {
  readonly collapsed: boolean;
  readonly workspaces: readonly WorkspaceItem[];
  readonly sessions: readonly SessionItem[];
  readonly activeSessionId?: string;
  readonly status?: FrameDataStatus;
  readonly workspaceTools?: WorkspaceTools;
  readonly onCollapse: () => void;
  /** `newSlot` is set when the user held Ctrl or Cmd: open the session beside the others. */
  readonly onSelectSession: (session: SessionItem, options: { readonly newSlot: boolean }) => void;
  readonly onNewSession: (workspaceId?: string) => void;
}

const STATUS_META: Record<SessionStatus, { readonly label: string; readonly dotClass: string }> = {
  ready: { label: "ready", dotClass: "bg-status-success" },
  running: { label: "running", dotClass: "bg-status-info" },
  needs_approval: { label: "needs you", dotClass: "bg-status-warning" },
  waiting: { label: "waiting", dotClass: "bg-status-warning" },
  failed: { label: "failed", dotClass: "bg-status-danger" },
};

export function Sidebar({ collapsed, workspaces, sessions, activeSessionId, status, workspaceTools, onCollapse, onSelectSession, onNewSession }: SidebarProps) {
  const [query, setQuery] = useState("");
  const [closedWorkspaces, setClosedWorkspaces] = useState<Record<string, boolean>>({});

  const normalizedQuery = query.trim().toLowerCase();

  const groupedWorkspaces = useMemo(() => {
    return workspaces
      .map((ws) => {
        const wsMatches =
          normalizedQuery.length > 0 && (ws.name.toLowerCase().includes(normalizedQuery) || (ws.branch ?? "").toLowerCase().includes(normalizedQuery));
        const wsSessions = sessions.filter((s) => {
          if (s.workspaceId !== ws.id) return false;
          if (!normalizedQuery || wsMatches) return true;
          return (
            s.title.toLowerCase().includes(normalizedQuery) ||
            s.vendor.toLowerCase().includes(normalizedQuery) ||
            s.model.toLowerCase().includes(normalizedQuery) ||
            s.status.toLowerCase().includes(normalizedQuery)
          );
        });
        return { workspace: ws, sessions: wsSessions, matchesQuery: !normalizedQuery || wsMatches || wsSessions.length > 0 };
      })
      .filter((entry) => entry.matchesQuery);
  }, [workspaces, sessions, normalizedQuery]);

  if (collapsed) {
    return null;
  }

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
            <Tooltip content="Collapse sidebar" shortcut="⌘B" side="bottom">
              <IconButton
                size="xs"
                variant="ghost"
                label="Collapse sidebar"
                onClick={onCollapse}
                icon={<PanelLeftClose className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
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
                  {workspace.env && workspace.branch ? (
                    <Badge variant="env" env={workspace.env} className="max-w-[92px] truncate px-1.5 py-0 text-caption">
                      {workspace.branch}
                    </Badge>
                  ) : null}
                  {workspaceTools?.renderMenu(workspace)}
                  <IconButton
                    size="xs"
                    variant="ghost"
                    label={`New session in ${workspace.name}`}
                    onClick={() => onNewSession(workspace.id)}
                    icon={<Plus className="size-[var(--icon-xs)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
                  />
                </div>
              }
            >
              {isOpen ? (
                wsSessions.length === 0 ? (
                  <div className="px-2.5 py-1 text-caption text-fg-subtle">No sessions yet</div>
                ) : (
                  wsSessions.map((session) => {
                    const status = STATUS_META[session.status];
                    return (
                      <SidebarItem
                        key={session.id}
                        selected={session.id === activeSessionId}
                        onClick={(event) => onSelectSession(session, { newSlot: event.metaKey || event.ctrlKey })}
                        icon={<Bot className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
                        label={session.title}
                        secondary={
                          <span className="flex min-w-0 items-center gap-1">
                            <span className={cn("inline-block size-1.5 shrink-0 rounded-full", status.dotClass)} aria-hidden />
                            <span className="min-w-0 truncate">{session.statusDetail ? `${status.label} · ${session.statusDetail}` : status.label}</span>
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
                  })
                )
              ) : null}
            </SidebarSection>
          );
        })
      )}
    </SidebarShell>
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
