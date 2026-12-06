import { describe, expect, it } from "vitest";
import type { WorkItemDetailVM, WorkItemLinkVM, WorkItemSnapshotVM, WorkItemSummaryVM } from "../../data";
import {
  activityRowsOf,
  applyViewFilter,
  COLUMN_LABELS,
  checklistProgressOf,
  DEFAULT_DISPLAY,
  GROUPING_LABELS,
  groupItems,
  hasAgentsOf,
  isSnapshotStale,
  jiraUrlOf,
  matchesQuery,
  moveSelection,
  newSessionSeedFor,
  planProgressLabel,
  planProgressOf,
  projectOf,
  RECENT_VIEW_LIMIT,
  runningAgentsOf,
  STATUS_GROUP_LABELS,
  sidebarViewsOf,
  stepsAfterAdd,
  stepsAfterRemove,
  stepsAfterToggle,
  visibleRowIds,
  type WorkitemsSidebarInput,
  type WorkitemsViewId,
  withColumn,
  withGroupCollapsed,
  withGrouping,
} from "./workitemsModel";

const NOW = 1_800_000_000_000;
const hour = 3_600_000;

let seq = 0;

function summary(init: Partial<WorkItemSummaryVM> = {}): WorkItemSummaryVM {
  seq += 1;
  return {
    itemId: init.itemId ?? `item-${seq}`,
    kind: init.kind ?? "jira",
    externalKey: init.externalKey ?? "PROJ-12",
    externalSite: init.externalSite ?? "acme.atlassian.net",
    boardKey: init.boardKey ?? "",
    key: init.key ?? init.externalKey ?? "PROJ-12",
    workspaceId: init.workspaceId ?? "ws1",
    statusCategory: init.statusCategory ?? "todo",
    archivedAtMs: init.archivedAtMs ?? null,
    revision: init.revision ?? 1,
    createdAtMs: init.createdAtMs ?? NOW - 48 * hour,
    updatedAtMs: init.updatedAtMs ?? NOW - 2 * hour,
    vaultLocked: init.vaultLocked ?? false,
    title: init.title ?? "Fix the retry policy",
    snapshot: init.snapshot ?? null,
    pullRequests: init.pullRequests ?? [],
  };
}

function link(init: Partial<WorkItemLinkVM> & { targetKind?: WorkItemLinkVM["targetKind"] }): WorkItemLinkVM {
  seq += 1;
  return {
    linkId: init.linkId ?? `link-${seq}`,
    itemId: init.itemId ?? "item-1",
    targetKind: init.targetKind ?? "session",
    targetRef: init.targetRef ?? "sess-1",
    source: init.source ?? "prompt",
    state: init.state ?? "linked",
    firstAtMs: init.firstAtMs ?? NOW - 5 * hour,
    lastAtMs: init.lastAtMs ?? NOW - hour,
  };
}

function detailOf(item: WorkItemSummaryVM, links: readonly WorkItemLinkVM[], steps: WorkItemDetailVM["steps"] = []): WorkItemDetailVM {
  return {
    ...item,
    roots: [],
    links,
    steps,
    note: null,
    sessionPlans: [],
  };
}

describe("sidebar views (task-hub §8.1)", () => {
  const jiraA = summary({ externalKey: "PROJ-1", key: "PROJ-1" });
  const jiraB = summary({ externalKey: "OPS-7", key: "OPS-7", workspaceId: "ws2" });
  const localA = summary({ kind: "local", externalKey: "", boardKey: "PAY-3", key: "PAY-3", workspaceId: "ws2" });
  const items = [jiraA, jiraB, localA];
  const runningSession = link({ targetRef: "sess-running" });
  const details = new Map([
    [jiraA.itemId, detailOf(jiraA, [runningSession])],
    [jiraB.itemId, detailOf(jiraB, [])],
  ]);
  const input: WorkitemsSidebarInput = {
    items,
    details,
    runningIds: new Set(["sess-running"]),
    workspaceName: (id) => (id === "ws1" ? "fugue" : id === "ws2" ? "base-doc" : ""),
    mineItems: [jiraA],
  };

  it("lists Mine, Agents running, Recent, All, one view per Jira project, then Local per workspace", () => {
    const views = sidebarViewsOf(input);
    expect(views.map((view) => view.id)).toEqual(["mine", "agents", "recent", "all", "project:PROJ", "project:OPS", "local:ws2"]);
    expect(views.map((view) => view.label)).toEqual(["Mine", "Agents running", "Recent", "All work items", "PROJ", "OPS", "Local · base-doc"]);
  });

  it("counts agents running from hydrated links intersecting the running sessions", () => {
    const views = sidebarViewsOf(input);
    expect(views.find((view) => view.id === "agents")?.count).toBe(1);
  });

  it("counts Mine from the host's Mine answer and falls back to 0 while it loads", () => {
    expect(sidebarViewsOf({ ...input, mineItems: undefined }).find((view) => view.id === "mine")?.count).toBe(0);
  });

  it("Recent holds at most the recent limit", () => {
    const many = Array.from({ length: RECENT_VIEW_LIMIT + 5 }, () => summary());
    expect(applyViewFilter("recent", many, details, new Set())).toHaveLength(RECENT_VIEW_LIMIT);
  });

  it("filters per project by the Jira key prefix and per workspace for local items", () => {
    expect(applyViewFilter("project:OPS" as WorkitemsViewId, items, details, new Set())).toEqual([jiraB]);
    expect(applyViewFilter("local:ws2" as WorkitemsViewId, items, details, new Set())).toEqual([localA]);
    expect(applyViewFilter("project:PAY" as WorkitemsViewId, items, details, new Set())).toEqual([]);
  });

  it("keeps everything for all and mine (the host filters mine)", () => {
    expect(applyViewFilter("all", items, details, new Set())).toEqual(items);
    expect(applyViewFilter("mine", items, details, new Set())).toEqual(items);
  });
});

describe("grouping and display (task-hub §8.1)", () => {
  const todo = summary({ statusCategory: "todo", externalKey: "PROJ-1", key: "PROJ-1" });
  const doing = summary({ statusCategory: "in_progress", externalKey: "PROJ-2", key: "PROJ-2", workspaceId: "ws2" });
  const done = summary({ statusCategory: "done", externalKey: "OPS-3", key: "OPS-3" });
  const local = summary({ kind: "local", externalKey: "", boardKey: "PAY-4", key: "PAY-4", statusCategory: "done" });
  const items = [doing, todo, done, local];
  const withAgent = detailOf(doing, [link({ targetKind: "session", targetRef: "sess-9" })]);
  const details = new Map([[doing.itemId, withAgent]]);
  const context = { details, workspaceName: (id: string) => (id === "ws1" ? "fugue" : "base-doc") };

  it("groups by status category in todo, in progress, done order with counts", () => {
    const groups = groupItems(items, "status", context);
    expect(groups.map((group) => group.id)).toEqual(["status:todo", "status:in_progress", "status:done"]);
    expect(groups.map((group) => group.items.length)).toEqual([1, 1, 2]);
    expect(STATUS_GROUP_LABELS.done).toBe("Done");
  });

  it("groups by project, by workspace name, and by has agent", () => {
    expect(groupItems(items, "project", context).map((group) => group.id)).toEqual(["project:PROJ", "project:OPS", "project:PAY"]);
    expect(groupItems(items, "workspace", context).map((group) => group.label)).toEqual(["base-doc", "fugue"]);
    const agentGroups = groupItems(items, "agent", context);
    expect(agentGroups.map((group) => group.id)).toEqual(["agent:with", "agent:without"]);
    expect(agentGroups[0]?.items).toEqual([doing]);
  });

  it("collapses groups and the collapsed group shows no rows", () => {
    const groups = groupItems(items, "status", context);
    const collapsed = withGroupCollapsed(DEFAULT_DISPLAY, "status:done", true);
    expect(visibleRowIds(groups, collapsed)).toEqual([todo.itemId, doing.itemId]);
    expect(visibleRowIds(groups, DEFAULT_DISPLAY)).toHaveLength(4);
    const reopened = withGroupCollapsed(collapsed, "status:done", false);
    expect(reopened.collapsed.has("status:done")).toBe(false);
  });

  it("switching the grouping resets the collapsed groups", () => {
    const collapsed = withGroupCollapsed(DEFAULT_DISPLAY, "status:todo", true);
    expect(withGrouping(collapsed, "project").collapsed.size).toBe(0);
    expect(withGrouping(DEFAULT_DISPLAY, "status")).toBe(DEFAULT_DISPLAY);
  });

  it("toggles columns off and on", () => {
    const withoutPrs = withColumn(DEFAULT_DISPLAY, "prs", false);
    expect(withoutPrs.columns.prs).toBe(false);
    expect(withColumn(withoutPrs, "prs", true).columns.prs).toBe(true);
    expect(Object.keys(COLUMN_LABELS)).toEqual(["agents", "prs", "checklist", "updated"]);
    expect(Object.keys(GROUPING_LABELS)).toEqual(["status", "project", "workspace", "agent"]);
  });
});

describe("stale detection (task-hub §8.3)", () => {
  const snapshot = (fetchedAtMs: number): WorkItemSnapshotVM => ({
    source: "transcript",
    statusName: "In Review",
    statusCategory: "in_progress",
    fetchedAtMs,
    title: "t",
    assignee: "",
    fields: {},
  });

  it("flags a snapshot older than 24 h and not a fresh one", () => {
    expect(isSnapshotStale(snapshot(NOW - 25 * hour).fetchedAtMs, NOW)).toBe(true);
    expect(isSnapshotStale(snapshot(NOW - 23 * hour).fetchedAtMs, NOW)).toBe(false);
    expect(isSnapshotStale(undefined, NOW)).toBe(false);
  });
});

describe("keyboard navigation (TH-E10)", () => {
  const ids = ["a", "b", "c"];

  it("moves down with J and up with K, clamping at the ends", () => {
    expect(moveSelection(ids, "a", 1)).toBe("b");
    expect(moveSelection(ids, "c", 1)).toBe("c");
    expect(moveSelection(ids, "b", -1)).toBe("a");
    expect(moveSelection(ids, "a", -1)).toBe("a");
  });

  it("starts on the first row without a selection and re-anchors when the selection vanished", () => {
    expect(moveSelection(ids, null, 1)).toBe("a");
    expect(moveSelection(ids, "gone", -1)).toBe("a");
    expect(moveSelection([], null, 1)).toBeNull();
  });
});

describe("checklist and detail helpers", () => {
  const steps = [
    { stepId: "s1", position: 0, done: true, content: "write the plan" },
    { stepId: "s2", position: 1, done: false, content: "run e2e" },
  ];

  it("counts the checklist progress of a hydrated item and none of an unhydrated one", () => {
    const item = summary();
    expect(checklistProgressOf(detailOf(item, [], steps))).toEqual({ done: 1, total: 2 });
    expect(checklistProgressOf(undefined)).toBeNull();
  });

  it("adds, toggles and removes steps as whole-list UpdateSteps payloads", () => {
    expect(stepsAfterAdd(steps, "review")).toEqual([...steps.map(({ stepId, done, content }) => ({ stepId, done, content })), { content: "review" }]);
    expect(stepsAfterToggle(steps, "s2", true)).toEqual([
      { stepId: "s1", done: true, content: "write the plan" },
      { stepId: "s2", done: true, content: "run e2e" },
    ]);
    expect(stepsAfterRemove(steps, "s1")).toEqual([{ stepId: "s2", done: false, content: "run e2e" }]);
  });

  it("summarizes an agent plan's progress", () => {
    expect(planProgressOf([{ status: "completed" }, { status: "in_progress" }, { status: "pending" }])).toEqual({ done: 1, total: 3 });
    expect(planProgressLabel({ done: 1, total: 3 })).toBe("1/3");
  });

  it("counts running agents from linked sessions in the running set", () => {
    const item = summary();
    const links = [link({ targetRef: "sess-1" }), link({ targetRef: "sess-2", state: "suggested" }), link({ targetKind: "team", targetRef: "team-1" })];
    expect(runningAgentsOf(detailOf(item, links), new Set(["sess-1", "team-1"]))).toBe(2);
    expect(runningAgentsOf(undefined, new Set(["sess-1"]))).toBe(0);
    expect(hasAgentsOf(detailOf(item, links))).toBe(true);
    expect(hasAgentsOf(detailOf(item, []))).toBe(false);
  });

  it("seeds a new session in the item's workspace with the key prefilled", () => {
    expect(newSessionSeedFor(summary({ key: "PROJ-12", workspaceId: "ws2" }))).toEqual({ workspaceId: "ws2", prompt: "PROJ-12" });
  });
});

describe("rows, queries and links", () => {
  it("matches the filter over key and title, case-insensitively", () => {
    const item = summary({ key: "PROJ-12", title: "Fix the retry policy" });
    expect(matchesQuery(item, "proj")).toBe(true);
    expect(matchesQuery(item, "RETRY POLICY")).toBe(true);
    expect(matchesQuery(item, "webhook")).toBe(false);
    expect(matchesQuery(item, "  ")).toBe(true);
  });

  it("derives the project prefix and the browse URL", () => {
    expect(projectOf(summary({ externalKey: "PROJ-12" }))).toBe("PROJ");
    expect(projectOf(summary({ kind: "local", externalKey: "", boardKey: "PAY-7" }))).toBe("PAY");
    expect(jiraUrlOf(summary({ externalKey: "PROJ-12", externalSite: "acme.atlassian.net" }))).toBe("https://acme.atlassian.net/browse/PROJ-12");
    expect(jiraUrlOf(summary({ kind: "local", externalKey: "", boardKey: "PAY-7" }))).toBeNull();
  });

  it("lists activity rows newest-touch first, hides dismissed links and labels sources", () => {
    const rows = activityRowsOf([
      link({ targetRef: "sess-old", lastAtMs: NOW - 3 * hour }),
      link({ targetRef: "owner/repo#12", targetKind: "pr", lastAtMs: NOW - hour }),
      link({ targetRef: "sess-gone", state: "dismissed" }),
    ]);
    expect(rows.map((row) => row.targetLabel)).toEqual(["Pull request #12", "Session sess-old"]);
    expect(rows[0]?.sourceLabel).toBe("Prompt");
  });
});
