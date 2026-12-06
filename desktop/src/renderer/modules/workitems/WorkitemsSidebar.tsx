// The sidebar the frame shows while the Tasks section is active (task-hub
// §8.1): Mine, Agents running, Recent, All, one view per Jira project and one
// Local view per workspace. Selection lives in the module's view store.

import { Bot, Clock, FolderGit2, ListTodo, User } from "lucide-react";
import { useMemo } from "react";
import { EmptyState, SidebarItem, SidebarSection, SidebarShell, Skeleton } from "../../../kit";
import { useVendorSessions, useWorkItemDetails, useWorkItems, useWorkspaces, type WorkItemSummaryVM } from "../../data";
import { useWorkitemsView, workitemsViewStore } from "./viewStore";
import { sidebarViewsOf, viewListFilter, type WorkitemsViewId } from "./workitemsModel";

const VIEW_ICONS: Readonly<Record<"mine" | "agents" | "recent" | "all", typeof User>> = {
  mine: User,
  agents: Bot,
  recent: Clock,
  all: ListTodo,
};

export function WorkitemsSidebar() {
  const viewId = useWorkitemsView((state) => state.viewId);
  const selectView = workitemsViewStore.getState().selectView;

  const all = useWorkItems({ view: "all" });
  const mine = useWorkItems({ view: "mine" });
  const workspaces = useWorkspaces();
  const sessions = useVendorSessions();
  const items: readonly WorkItemSummaryVM[] = all.data ?? [];
  const details = useWorkItemDetails(items.map((item) => item.itemId));
  const runningIds = useMemo(
    () => new Set((sessions.data ?? []).filter((session) => session.state === "running").map((session) => session.sessionId)),
    [sessions.data],
  );
  const workspaceName = useMemo(() => {
    const byId = new Map((workspaces.data ?? []).map((workspace) => [workspace.id, workspace.name]));
    return (id: string) => byId.get(id) ?? "";
  }, [workspaces.data]);

  const views = useMemo(
    () => sidebarViewsOf({ items, details, runningIds, workspaceName, mineItems: mine.data }),
    [items, details, runningIds, workspaceName, mine.data],
  );

  return (
    <SidebarShell
      ariaLabel="Task views"
      header={<span className="text-small font-medium text-fg select-none">Tasks</span>}
      toolbar={
        <p className="text-caption text-fg-muted" data-testid="workitems-view-hint">
          {viewListFilter(viewId).view === "mine"
            ? "Activity of your account, plus Mine JQL when Jira is connected."
            : "Every work item the host has observed."}
        </p>
      }
    >
      {all.isLoading && !all.data ? (
        <div className="flex flex-col gap-1.5" data-testid="workitems-sidebar-loading">
          <Skeleton className="h-4 w-28" />
          <Skeleton className="h-8 w-full" />
          <Skeleton className="h-8 w-full" />
        </div>
      ) : all.error ? (
        <EmptyState title="Work items are unavailable" description="The host did not answer the work item list." />
      ) : (
        <SidebarSection label="Views">
          {views.map((view) => {
            const Icon = VIEW_ICONS[view.id as "mine" | "agents" | "recent" | "all"] ?? (view.id.startsWith("local:") ? FolderGit2 : ListTodo);
            const active = view.id === viewId;
            return (
              <SidebarItem
                key={view.id}
                selected={active}
                aria-current={active || undefined}
                data-testid="workitems-view"
                data-view-id={view.id}
                onClick={() => selectView(view.id as WorkitemsViewId)}
                icon={<Icon className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
                label={view.label}
                trailing={<span className="kit-tabular text-caption text-fg-subtle">{view.count}</span>}
              />
            );
          })}
        </SidebarSection>
      )}
    </SidebarShell>
  );
}
