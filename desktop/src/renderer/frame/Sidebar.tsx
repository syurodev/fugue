import { Bot, ChevronDown, ChevronRight, FolderGit2, PanelLeftClose, Plus } from "lucide-react";
import { useMemo, useState } from "react";
import { Badge, Button, cn, IconButton, ScrollArea, TextField, Tooltip } from "../../kit";
import type { SessionItem, SessionStatus, WorkspaceItem } from "./types";

export interface SidebarProps {
  readonly collapsed: boolean;
  readonly workspaces: readonly WorkspaceItem[];
  readonly sessions: readonly SessionItem[];
  readonly activeSessionId?: string;
  readonly onCollapse: () => void;
  readonly onSelectSession: (session: SessionItem) => void;
  readonly onNewSession: (workspaceId?: string) => void;
}

const STATUS_META: Record<SessionStatus, { readonly label: string; readonly dotClass: string }> = {
  ready: { label: "ready", dotClass: "bg-status-success" },
  running: { label: "running", dotClass: "bg-status-info" },
  needs_approval: { label: "needs you", dotClass: "bg-status-warning" },
  waiting: { label: "waiting", dotClass: "bg-status-warning" },
  failed: { label: "failed", dotClass: "bg-status-danger" },
};

export function Sidebar({ collapsed, workspaces, sessions, activeSessionId, onCollapse, onSelectSession, onNewSession }: SidebarProps) {
  const [query, setQuery] = useState("");
  const [closedWorkspaces, setClosedWorkspaces] = useState<Record<string, boolean>>({});

  const normalizedQuery = query.trim().toLowerCase();

  const groupedWorkspaces = useMemo(() => {
    return workspaces
      .map((ws) => {
        const wsMatches = normalizedQuery.length > 0 && (ws.name.toLowerCase().includes(normalizedQuery) || ws.branch.toLowerCase().includes(normalizedQuery));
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
    <aside
      aria-label="Workspaces and sessions"
      data-testid="app-sidebar"
      className="flex w-[var(--sidebar-w)] shrink-0 flex-col overflow-hidden rounded-island bg-canvas-bg"
    >
      <div className="flex h-[var(--tab-height)] shrink-0 items-center justify-between border-b border-border-subtle px-md">
        <span className="text-small font-medium text-fg select-none">Workspaces</span>
        <div className="flex items-center gap-xxs">
          <Tooltip content="New session" side="bottom">
            <IconButton
              size="xs"
              variant="ghost"
              label="New session"
              onClick={() => onNewSession(workspaces[0]?.id)}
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
      </div>

      <div className="flex shrink-0 flex-col gap-sm p-md pb-xs">
        <Button
          size="sm"
          variant="secondary"
          className="w-full justify-start"
          icon={<Plus className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
          onClick={() => onNewSession(workspaces[0]?.id)}
        >
          New session
        </Button>

        <TextField variant="search" aria-label="Filter workspaces and sessions" placeholder="Filter sessions..." value={query} onValueChange={setQuery} />
      </div>

      <ScrollArea className="min-h-0 flex-1" viewportClassName="px-xs py-xs">
        {groupedWorkspaces.length === 0 ? (
          <div className="flex flex-col items-center gap-md px-md py-xl text-center">
            <p className="text-small text-fg-muted">No matching workspaces or sessions.</p>
            {normalizedQuery ? (
              <Button size="sm" variant="ghost" onClick={() => setQuery("")}>
                Clear filter
              </Button>
            ) : null}
          </div>
        ) : (
          <div className="flex flex-col gap-sm">
            {groupedWorkspaces.map(({ workspace, sessions: wsSessions }) => {
              const isOpen = normalizedQuery.length > 0 || !closedWorkspaces[workspace.id];
              return (
                <section key={workspace.id} className="flex flex-col gap-xxs">
                  <div className="group flex min-h-[var(--row-dense-height)] items-center justify-between gap-xs rounded-sm px-xs hover:bg-hover-wash">
                    <button
                      type="button"
                      onClick={() => toggleWorkspace(workspace.id)}
                      aria-expanded={isOpen}
                      className="kit-focus-ring flex min-w-0 flex-1 cursor-pointer items-center gap-xs rounded-sm py-xxs text-left"
                    >
                      {isOpen ? (
                        <ChevronDown className="size-[var(--icon-xs)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
                      ) : (
                        <ChevronRight className="size-[var(--icon-xs)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
                      )}
                      <FolderGit2 className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
                      <span className="truncate text-small font-medium text-fg">{workspace.name}</span>
                    </button>

                    <div className="flex shrink-0 items-center gap-xxs">
                      <Badge variant="env" env={workspace.env} className="max-w-[84px] truncate px-xs py-0 text-caption">
                        {workspace.branch}
                      </Badge>
                      <IconButton
                        size="xs"
                        variant="ghost"
                        label={`New session in ${workspace.name}`}
                        onClick={() => onNewSession(workspace.id)}
                        className="hidden group-hover:inline-flex group-focus-within:inline-flex"
                        icon={<Plus className="size-[var(--icon-xs)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
                      />
                    </div>
                  </div>

                  {isOpen ? (
                    <div className="flex flex-col gap-xxs pl-md">
                      {wsSessions.length === 0 ? (
                        <div className="px-md py-xs text-caption text-fg-subtle">No sessions yet</div>
                      ) : (
                        wsSessions.map((session) => {
                          const selected = session.id === activeSessionId;
                          const status = STATUS_META[session.status];
                          return (
                            <button
                              key={session.id}
                              type="button"
                              onClick={() => onSelectSession(session)}
                              aria-current={selected ? "true" : undefined}
                              className={cn(
                                "kit-focus-ring flex min-h-[var(--row-height)] w-full cursor-pointer items-center justify-between gap-sm rounded-sm px-sm py-xs text-left transition-colors duration-[var(--duration-snappy)]",
                                selected ? "bg-selected-wash" : "hover:bg-hover-wash active:bg-pressed-wash",
                              )}
                            >
                              <div className="flex min-w-0 flex-1 items-center gap-sm">
                                <Bot className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
                                <div className="flex min-w-0 flex-1 flex-col">
                                  <span className="truncate text-body text-fg">{session.title}</span>
                                  <span className="flex items-center gap-xs text-caption text-fg-muted">
                                    <span className={cn("inline-block size-[var(--space-sm)] shrink-0 rounded-full", status.dotClass)} aria-hidden />
                                    <span className="truncate">{session.statusDetail ? `${status.label} · ${session.statusDetail}` : status.label}</span>
                                  </span>
                                </div>
                              </div>
                              {session.pendingCount && session.pendingCount > 0 ? (
                                <Badge variant="status" status="warning" className="px-xs py-0 text-caption">
                                  {session.pendingCount}
                                </Badge>
                              ) : null}
                            </button>
                          );
                        })
                      )}
                    </div>
                  ) : null}
                </section>
              );
            })}
          </div>
        )}
      </ScrollArea>
    </aside>
  );
}
