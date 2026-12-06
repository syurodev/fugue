// Pure model of the task hub's list and sidebar (task-hub §8.1, §8.3):
// sidebar views, grouping, display columns, stale detection, checklist
// progress and the row keyboard model. No React and no host access here.

import type { WorkItemDetailVM, WorkItemLinkSourceVM, WorkItemLinkVM, WorkItemStatusCategoryVM, WorkItemSummaryVM } from "../../data";
import { formatCountdown } from "../../data";

/** A snapshot older than this renders with the "stale" cue (task-hub §8.3). */
export const STALE_AFTER_MS = 24 * 60 * 60 * 1000;

/** How many items the Recent view holds. */
export const RECENT_VIEW_LIMIT = 25;

export function isSnapshotStale(fetchedAtMs: number | undefined, nowMs: number): boolean {
  return fetchedAtMs !== undefined && fetchedAtMs > 0 && nowMs - fetchedAtMs > STALE_AFTER_MS;
}

export interface ChecklistProgress {
  readonly done: number;
  readonly total: number;
}

/** The user's checklist progress of a hydrated item; null while the row is not hydrated or the vault hides the steps. */
export function checklistProgressOf(detail: WorkItemDetailVM | undefined): ChecklistProgress | null {
  if (!detail) return null;
  return { done: detail.steps.filter((step) => step.done).length, total: detail.steps.length };
}

/** The read-only progress of one agent session's latest plan item. */
export function planProgressOf(steps: readonly { readonly status: string }[]): ChecklistProgress {
  return { done: steps.filter((step) => step.status === "completed").length, total: steps.length };
}

export function planProgressLabel(progress: ChecklistProgress): string {
  return `${progress.done}/${progress.total}`;
}

/**
 * How many of the item's linked sessions are running right now. Linked teams
 * are counted too when their team id is in the running set (the frame's live
 * session list carries session ids only, so teams usually resolve to 0).
 */
export function runningAgentsOf(detail: WorkItemDetailVM | undefined, runningIds: ReadonlySet<string>): number {
  if (!detail) return 0;
  return detail.links.filter(
    (link) => link.state === "linked" && (link.targetKind === "session" || link.targetKind === "team") && runningIds.has(link.targetRef),
  ).length;
}

/** The item has at least one linked session or team (any state). */
export function hasAgentsOf(detail: WorkItemDetailVM | undefined): boolean {
  if (!detail) return false;
  return detail.links.some((link) => link.state === "linked" && (link.targetKind === "session" || link.targetKind === "team"));
}

/** The Jira project prefix of an item: `PROJ` for `PROJ-12`, the board prefix for a local item. */
export function projectOf(item: WorkItemSummaryVM): string {
  const key = item.kind === "jira" ? item.externalKey : item.boardKey;
  const dash = key.indexOf("-");
  return dash > 0 ? key.slice(0, dash) : key;
}

/** A case-insensitive substring match over key and title. */
export function matchesQuery(item: WorkItemSummaryVM, query: string): boolean {
  const needle = query.trim().toLowerCase();
  if (needle === "") return true;
  return item.key.toLowerCase().includes(needle) || item.title.toLowerCase().includes(needle);
}

export function jiraUrlOf(item: WorkItemSummaryVM): string | null {
  if (item.kind !== "jira" || item.externalSite === "" || item.externalKey === "") return null;
  return `https://${item.externalSite}/browse/${item.externalKey}`;
}

export function updatedAtLabel(item: WorkItemSummaryVM, nowMs: number): string {
  // Negative delta: the countdown renders past times as "45m ago".
  return formatCountdown(item.updatedAtMs - nowMs);
}

export function formatReadAt(fetchedAtMs: number, nowMs: number): string {
  return formatCountdown(fetchedAtMs - nowMs);
}

// --- Sidebar views (task-hub §8.1) -------------------------------------

export type WorkitemsViewId = "all" | "mine" | "agents" | "recent" | `project:${string}` | `local:${string}`;

export interface WorkitemsViewSpec {
  readonly id: WorkitemsViewId;
  readonly label: string;
  readonly count: number;
}

export interface WorkitemsSidebarInput {
  readonly items: readonly WorkItemSummaryVM[];
  readonly details: ReadonlyMap<string, WorkItemDetailVM>;
  readonly runningIds: ReadonlySet<string>;
  readonly workspaceName: (workspaceId: string) => string;
  /** The host's Mine answer (activity + mine_jql); absent while it is still loading. */
  readonly mineItems: readonly WorkItemSummaryVM[] | undefined;
}

/**
 * The sidebar's view list: Mine, Agents running, Recent, All, one entry per
 * known Jira project, then one Local entry per workspace with local items.
 */
export function sidebarViewsOf(input: WorkitemsSidebarInput): readonly WorkitemsViewSpec[] {
  const views: WorkitemsViewSpec[] = [
    { id: "mine", label: "Mine", count: input.mineItems?.length ?? 0 },
    {
      id: "agents",
      label: "Agents running",
      count: input.items.filter((item) => runningAgentsOf(input.details.get(item.itemId), input.runningIds) > 0).length,
    },
    { id: "recent", label: "Recent", count: Math.min(input.items.length, RECENT_VIEW_LIMIT) },
    { id: "all", label: "All work items", count: input.items.length },
  ];
  const projects = new Map<string, number>();
  const locals = new Map<string, number>();
  for (const item of input.items) {
    if (item.kind === "jira") projects.set(projectOf(item), (projects.get(projectOf(item)) ?? 0) + 1);
    else locals.set(item.workspaceId, (locals.get(item.workspaceId) ?? 0) + 1);
  }
  for (const [project, count] of projects) views.push({ id: `project:${project}`, label: project, count });
  for (const [workspaceId, count] of locals) {
    views.push({ id: `local:${workspaceId}`, label: `Local · ${input.workspaceName(workspaceId) || workspaceId}`, count });
  }
  return views;
}

/** The host-side list filter a view needs; everything else is filtered here. */
export function viewListFilter(id: WorkitemsViewId): { view: "mine" | "all" } {
  return { view: id === "mine" ? "mine" : "all" };
}

/** The items a view keeps from the all-workspace list (never reorders; the host already sorts by update time). */
export function applyViewFilter(
  id: WorkitemsViewId,
  items: readonly WorkItemSummaryVM[],
  details: ReadonlyMap<string, WorkItemDetailVM>,
  runningIds: ReadonlySet<string>,
): readonly WorkItemSummaryVM[] {
  switch (id) {
    case "mine":
    case "all":
      return items;
    case "agents":
      return items.filter((item) => runningAgentsOf(details.get(item.itemId), runningIds) > 0);
    case "recent":
      return items.slice(0, RECENT_VIEW_LIMIT);
    default:
      if (id.startsWith("project:")) {
        const project = id.slice("project:".length);
        return items.filter((item) => item.kind === "jira" && projectOf(item) === project);
      }
      return items.filter((item) => item.kind === "local" && item.workspaceId === id.slice("local:".length));
  }
}

// --- Display: grouping, columns, collapse (task-hub §8.1) --------------

export type GroupingMode = "status" | "project" | "workspace" | "agent";

export const GROUPING_LABELS: Readonly<Record<GroupingMode, string>> = {
  status: "Status category",
  project: "Project",
  workspace: "Workspace",
  agent: "Has agent",
};

export type ColumnId = "agents" | "prs" | "checklist" | "updated";

export const COLUMN_LABELS: Readonly<Record<ColumnId, string>> = {
  agents: "Agents",
  prs: "Pull requests",
  checklist: "Checklist",
  updated: "Updated",
};

export interface DisplayState {
  readonly grouping: GroupingMode;
  readonly columns: Readonly<Record<ColumnId, boolean>>;
  /** Group ids the user collapsed; only meaningful while grouping is not `agent`. */
  readonly collapsed: ReadonlySet<string>;
}

export const DEFAULT_DISPLAY: DisplayState = {
  grouping: "status",
  columns: { agents: true, prs: true, checklist: true, updated: true },
  collapsed: new Set<string>(),
};

export function withGrouping(state: DisplayState, grouping: GroupingMode): DisplayState {
  return grouping === state.grouping ? state : { ...state, grouping, collapsed: new Set<string>() };
}

export function withColumn(state: DisplayState, column: ColumnId, visible: boolean): DisplayState {
  if (state.columns[column] === visible) return state;
  return { ...state, columns: { ...state.columns, [column]: visible } };
}

export function withGroupCollapsed(state: DisplayState, groupId: string, collapsed: boolean): DisplayState {
  const next = new Set(state.collapsed);
  if (collapsed) next.add(groupId);
  else next.delete(groupId);
  return { ...state, collapsed: next };
}

export interface RowGroupVM {
  readonly id: string;
  readonly label: string;
  readonly items: readonly WorkItemSummaryVM[];
}

export const STATUS_GROUP_ORDER: readonly WorkItemStatusCategoryVM[] = ["todo", "in_progress", "done"];

export const STATUS_GROUP_LABELS: Readonly<Record<WorkItemStatusCategoryVM, string>> = {
  todo: "Todo",
  in_progress: "In Progress",
  done: "Done",
};

export interface GroupingContext {
  readonly details: ReadonlyMap<string, WorkItemDetailVM>;
  readonly workspaceName: (workspaceId: string) => string;
}

/** Groups the visible items; the order is fixed per mode and empty groups are dropped. */
export function groupItems(items: readonly WorkItemSummaryVM[], grouping: GroupingMode, context: GroupingContext): readonly RowGroupVM[] {
  if (grouping === "status") {
    return STATUS_GROUP_ORDER.map((category) => ({
      id: `status:${category}`,
      label: STATUS_GROUP_LABELS[category],
      items: items.filter((item) => item.statusCategory === category),
    })).filter((group) => group.items.length > 0);
  }
  if (grouping === "project") {
    const groups: RowGroupVM[] = [];
    const seen = new Map<string, WorkItemSummaryVM[]>();
    for (const item of items) {
      const project = projectOf(item);
      const bucket = seen.get(project) ?? [];
      bucket.push(item);
      seen.set(project, bucket);
    }
    for (const [project, bucket] of seen) groups.push({ id: `project:${project}`, label: project, items: bucket });
    return groups;
  }
  if (grouping === "workspace") {
    const groups: RowGroupVM[] = [];
    const seen = new Map<string, WorkItemSummaryVM[]>();
    for (const item of items) {
      const bucket = seen.get(item.workspaceId) ?? [];
      bucket.push(item);
      seen.set(item.workspaceId, bucket);
    }
    for (const [workspaceId, bucket] of seen)
      groups.push({ id: `workspace:${workspaceId}`, label: context.workspaceName(workspaceId) || workspaceId, items: bucket });
    return groups;
  }
  const withAgent: WorkItemSummaryVM[] = [];
  const without: WorkItemSummaryVM[] = [];
  for (const item of items) {
    (hasAgentsOf(context.details.get(item.itemId)) ? withAgent : without).push(item);
  }
  return [
    { id: "agent:with", label: "Has agent", items: withAgent },
    { id: "agent:without", label: "No agent", items: without },
  ].filter((group) => group.items.length > 0);
}

/** The rows a collapsed state actually shows, in render order. */
export function visibleRowIds(groups: readonly RowGroupVM[], display: DisplayState): readonly string[] {
  const ids: string[] = [];
  for (const group of groups) {
    if (display.collapsed.has(group.id)) continue;
    for (const item of group.items) ids.push(item.itemId);
  }
  return ids;
}

// --- Keyboard (TH-E10) --------------------------------------------------

/** The selection after J (delta 1) or K (delta -1); it clamps and returns the current id when no row exists. */
export function moveSelection(ids: readonly string[], selected: string | null, delta: number): string | null {
  if (ids.length === 0) return null;
  if (selected === null) return ids[0] ?? null;
  const at = ids.indexOf(selected);
  if (at < 0) return ids[0] ?? null;
  const next = Math.min(ids.length - 1, Math.max(0, at + delta));
  return ids[next] ?? null;
}

// --- Detail helpers (task-hub §8.1) -------------------------------------

export const LINK_SOURCE_LABELS: Readonly<Record<WorkItemLinkSourceVM, string>> = {
  prompt: "Prompt",
  mcp_read: "Jira read",
  branch: "Branch",
  pr: "Pull request",
  mention: "Mention",
  manual: "Manual",
  team_proposal: "Team proposal",
  team_task: "Team task",
};

/** One activity row: a link with its source, dismissable (task-hub §8.1). */
export interface ActivityRowVM {
  readonly link: WorkItemLinkVM;
  readonly sourceLabel: string;
  readonly targetLabel: string;
}

const TARGET_KIND_LABELS: Readonly<Record<WorkItemLinkVM["targetKind"], string>> = {
  session: "Session",
  team: "Team",
  branch: "Branch",
  pr: "Pull request",
};

export function activityRowsOf(links: readonly WorkItemLinkVM[]): readonly ActivityRowVM[] {
  return links
    .filter((link) => link.state !== "dismissed")
    .map((link) => ({
      link,
      sourceLabel: LINK_SOURCE_LABELS[link.source],
      targetLabel: `${TARGET_KIND_LABELS[link.targetKind]} ${shortRefOf(link)}`.trim(),
    }))
    .sort((a, b) => b.link.lastAtMs - a.link.lastAtMs);
}

function shortRefOf(link: WorkItemLinkVM): string {
  if (link.targetKind === "pr") {
    const hash = link.targetRef.lastIndexOf("#");
    return hash >= 0 ? link.targetRef.slice(hash) : link.targetRef;
  }
  if (link.targetKind === "branch") {
    const colon = link.targetRef.indexOf(":");
    return colon >= 0 ? link.targetRef.slice(colon + 1) : link.targetRef;
  }
  return link.targetRef;
}

export function suggestedCountOf(links: readonly WorkItemLinkVM[]): number {
  return links.filter((link) => link.state === "suggested").length;
}

/** Replaces one step in a checklist (toggle, edit) or inserts/removes; returns the UpdateSteps payload. */
export interface StepPatchInput {
  readonly stepId?: string;
  readonly done?: boolean;
  readonly content?: string;
}

export function stepsAfterAdd(steps: WorkItemDetailVM["steps"], content: string): StepPatchInput[] {
  const next: StepPatchInput[] = steps.map((step) => ({ stepId: step.stepId, done: step.done, content: step.content }));
  next.push({ content });
  return next;
}

export function stepsAfterToggle(steps: WorkItemDetailVM["steps"], stepId: string, done: boolean): StepPatchInput[] {
  return steps.map((step) =>
    step.stepId === stepId ? { stepId: step.stepId, done, content: step.content } : { stepId: step.stepId, done: step.done, content: step.content },
  );
}

export function stepsAfterRemove(steps: WorkItemDetailVM["steps"], stepId: string): StepPatchInput[] {
  return steps.filter((step) => step.stepId !== stepId).map((step) => ({ stepId: step.stepId, done: step.done, content: step.content }));
}

/** The draft session seed a work item opens: the item's workspace with the key as the first message. */
export function newSessionSeedFor(item: WorkItemSummaryVM): { readonly workspaceId: string; readonly prompt: string } {
  return { workspaceId: item.workspaceId, prompt: item.key };
}
