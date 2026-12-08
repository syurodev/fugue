import { describe, expect, it } from "vitest";
import { buildSessionList } from "./sessionListModel";
import { buildSidebarTree, combineStates, folderName, rowLabel, rowState, type TreeNode, treeMove, visibleRows } from "./sidebarTree";
import type { SessionItem } from "./types";

const NOW = Date.parse("2026-12-08T12:00:00Z");
const H = 3_600_000;
const ago = (ms: number) => new Date(NOW - ms).toISOString();

const item = (id: string, over: Partial<SessionItem> = {}): SessionItem => ({
  id,
  workspaceId: "ws1",
  title: id,
  vendor: "claude",
  model: "sonnet",
  status: "ready",
  updatedAt: ago(2 * H),
  ...over,
});

const keys = (nodes: readonly TreeNode[]): string[] => nodes.flatMap((n) => [n.key, ...keys(n.children)]);

describe("grouping by branch", () => {
  it("puts sessions of one branch under one branch row, branches ordered by their newest session", () => {
    const tree = buildSidebarTree([item("a", { branch: "main" }), item("b", { branch: "feature/x" }), item("c", { branch: "main" })]);
    expect(tree.map((n) => [n.kind, n.branch, n.sessionCount])).toEqual([
      ["branch", "main", 2],
      ["branch", "feature/x", 1],
    ]);
    expect(tree[0]?.children.map((n) => n.session?.id)).toEqual(["a", "c"]);
    expect(tree[0]?.children.every((n) => n.level === 2)).toBe(true);
  });

  it("shows a separate worktree's folder and keeps it apart from the same branch name elsewhere", () => {
    const tree = buildSidebarTree([item("a", { branch: "main" }), item("b", { branch: "main", worktree: "/home/u/work/fugue-fug230/" })]);
    expect(tree).toHaveLength(2);
    expect(tree[0]?.worktreeFolder).toBeUndefined();
    expect(tree[1]?.worktreeFolder).toBe("fugue-fug230");
  });

  it("lists sessions with no known branch flat after the branches, as before", () => {
    const tree = buildSidebarTree([item("old1"), item("a", { branch: "main" }), item("old2")]);
    expect(tree.map((n) => [n.kind, n.level, n.session?.id ?? n.branch])).toEqual([
      ["branch", 1, "main"],
      ["session", 1, "old1"],
      ["session", 1, "old2"],
    ]);
  });

  it("an empty workspace has no rows", () => {
    expect(buildSidebarTree([])).toEqual([]);
  });
});

describe("a team under its lead", () => {
  const team = [
    item("lead", { branch: "main", teamId: "t1", leadSessionId: "lead", roleName: "lead", status: "waiting" }),
    item("m-b", { branch: "fugue/task/b", worktree: "/d/wt/b", teamId: "t1", leadSessionId: "lead", roleName: "backend", status: "running" }),
    item("m-a", { branch: "fugue/task/a", worktree: "/d/wt/a", teamId: "t1", leadSessionId: "lead", roleName: "architect" }),
    item("m-c", { branch: "fugue/task/c", worktree: "/d/wt/c", teamId: "t1", leadSessionId: "lead", roleName: "tester", status: "failed" }),
    item("lone", { branch: "main" }),
  ];

  it("nests members under the lead, in the lead's branch, ordered by role", () => {
    const tree = buildSidebarTree(team);
    expect(tree).toHaveLength(1);
    const branch = tree[0] as TreeNode;
    expect(branch.sessionCount).toBe(5);
    expect(branch.children.map((n) => [n.kind, n.session?.id])).toEqual([
      ["lead", "lead"],
      ["session", "lone"],
    ]);
    const lead = branch.children[0] as TreeNode;
    expect(lead.memberCount).toBe(3);
    expect(lead.children.map((n) => [n.kind, n.level, n.session?.roleName])).toEqual([
      ["member", 3, "architect"],
      ["member", 3, "backend"],
      ["member", 3, "tester"],
    ]);
  });

  it("combines the team's state: needs you, then failed, then running, then waiting, then ready", () => {
    expect(buildSidebarTree(team)[0]?.children[0]?.combined).toBe("failed");
    expect(combineStates(["ready", "waiting", "running"])).toBe("running");
    expect(combineStates(["ready", "needs_approval", "failed"])).toBe("needs_approval");
    expect(combineStates(["ready", "waiting"])).toBe("waiting");
    expect(combineStates(["closed", "ready"])).toBe("ready");
    expect(combineStates(["closed", "closed"])).toBe("closed");
  });

  it("reads a close by error as failed and a quiet close as closed", () => {
    expect(rowState(item("a", { closed: true, closedByError: true }))).toBe("failed");
    expect(rowState(item("a", { closed: true }))).toBe("closed");
    expect(rowState(item("a", { status: "running" }))).toBe("running");
  });

  it("shows a member whose lead is gone as a lone session under its own branch", () => {
    const tree = buildSidebarTree([item("m", { branch: "fugue/task/m", teamId: "t1", leadSessionId: "gone", roleName: "backend" })]);
    expect(tree.map((n) => [n.kind, n.branch])).toEqual([["branch", "fugue/task/m"]]);
    expect(tree[0]?.children.map((n) => [n.kind, n.level])).toEqual([["session", 2]]);
  });

  it("keeps a lead with no members in the list as a lone session", () => {
    const tree = buildSidebarTree([item("lead", { branch: "main", teamId: "t1", leadSessionId: "lead" })]);
    expect(tree[0]?.children[0]?.kind).toBe("session");
  });

  it("does not nest a member under a session that is itself a member", () => {
    const tree = buildSidebarTree([
      item("lead", { teamId: "t", leadSessionId: "lead" }),
      item("mid", { teamId: "t", leadSessionId: "lead" }),
      item("deep", { teamId: "t", leadSessionId: "mid" }),
    ]);
    expect(tree.map((n) => n.session?.id)).toEqual(["lead", "deep"]);
    expect(tree[0]?.children.map((n) => n.session?.id)).toEqual(["mid"]);
  });

  it("without a branch, a team sits at the top with members one level in", () => {
    const tree = buildSidebarTree([item("lead", { leadSessionId: "lead" }), item("m", { leadSessionId: "lead", roleName: "r" })]);
    expect(tree.map((n) => [n.kind, n.level])).toEqual([["lead", 1]]);
    expect(tree[0]?.children[0]?.level).toBe(2);
  });
});

describe("the closed fold keeps a closed lead while a member is open", () => {
  it("lists a closed lead with the open sessions", () => {
    const list = buildSessionList({
      sessions: [item("m", { leadSessionId: "lead" }), item("lead", { closed: true, leadSessionId: "lead" }), item("other", { closed: true })],
      filtering: false,
      pinnedIds: new Set(),
      seenIds: new Set(),
      expanded: false,
      pages: 1,
    });
    expect(list.open.map((s) => s.id)).toEqual(["m", "lead"]);
    expect(list.closedCount).toBe(1);
  });
});

describe("the keyboard", () => {
  const tree = buildSidebarTree([
    item("lead", { branch: "main", leadSessionId: "lead" }),
    item("m1", { branch: "x", leadSessionId: "lead", roleName: "a" }),
    item("m2", { branch: "x", leadSessionId: "lead", roleName: "b" }),
    item("lone", { branch: "main" }),
    item("other", { branch: "dev" }),
  ]);
  const none = new Set<string>();
  const open = visibleRows(tree, none, false);
  const order = open.map((r) => r.node.key);

  it("lists every row of an open tree in screen order with its place in the set", () => {
    expect(order).toEqual(["b:main", "l:lead", "s:m1", "s:m2", "s:lone", "b:dev", "s:other"]);
    expect(open.find((r) => r.node.key === "s:m2")).toMatchObject({ posInSet: 2, setSize: 2, parentKey: "l:lead" });
    expect(open[0]).toMatchObject({ expandable: true, expanded: true, parentKey: null });
  });

  it("hides the children of a collapsed group, and a typed filter opens everything", () => {
    expect(visibleRows(tree, new Set(["l:lead"]), false).map((r) => r.node.key)).toEqual(["b:main", "l:lead", "s:lone", "b:dev", "s:other"]);
    expect(visibleRows(tree, new Set(["l:lead"]), true)).toHaveLength(order.length);
  });

  it("moves with Down, Up, Home and End and stops at the ends", () => {
    expect(treeMove(open, "b:main", "ArrowDown")).toEqual({ focus: "l:lead" });
    expect(treeMove(open, "l:lead", "ArrowUp")).toEqual({ focus: "b:main" });
    expect(treeMove(open, "b:main", "ArrowUp")).toEqual({});
    expect(treeMove(open, "s:other", "ArrowDown")).toEqual({});
    expect(treeMove(open, "s:m1", "Home")).toEqual({ focus: "b:main" });
    expect(treeMove(open, "s:m1", "End")).toEqual({ focus: "s:other" });
  });

  it("Left closes an open group, then climbs to the parent; Right opens, then enters", () => {
    expect(treeMove(open, "l:lead", "ArrowLeft")).toEqual({ toggle: { key: "l:lead", open: false } });
    expect(treeMove(open, "s:m1", "ArrowLeft")).toEqual({ focus: "l:lead" });
    expect(treeMove(open, "b:main", "ArrowLeft")).toEqual({ toggle: { key: "b:main", open: false } });
    const closed = visibleRows(tree, new Set(["l:lead"]), false);
    expect(treeMove(closed, "l:lead", "ArrowLeft")).toEqual({ focus: "b:main" });
    expect(treeMove(closed, "l:lead", "ArrowRight")).toEqual({ toggle: { key: "l:lead", open: true } });
    expect(treeMove(open, "l:lead", "ArrowRight")).toEqual({ focus: "s:m1" });
  });

  it("does nothing for Left or Right on a leaf at the top, and recovers when the focused row is gone", () => {
    expect(treeMove(open, "s:other", "ArrowRight")).toEqual({});
    expect(treeMove(open, "s:lone", "ArrowLeft")).toEqual({ focus: "b:main" });
    expect(treeMove(open, "s:vanished", "ArrowDown")).toEqual({ focus: "b:main" });
    expect(treeMove([], "x", "Home")).toEqual({});
  });
});

describe("accessible names", () => {
  const tree = buildSidebarTree([
    item("lead", { title: "Plan the widget", branch: "main", leadSessionId: "lead", roleName: "lead", status: "running", updatedAt: ago(0) }),
    item("m", {
      title: "t",
      branch: "x",
      leadSessionId: "lead",
      roleName: "backend",
      vendor: "codex",
      model: "gpt-5",
      status: "needs_approval",
      statusDetail: "1 request",
      updatedAt: ago(5 * 60_000),
    }),
    item("lone", { title: "Fix login", branch: "main" }),
  ]);
  const branch = tree[0] as TreeNode;
  const lead = branch.children[0] as TreeNode;

  it("names a branch with its worktree and session count", () => {
    expect(rowLabel(branch, NOW)).toBe("Branch main, 3 sessions");
    expect(rowLabel({ ...branch, worktreeFolder: "wt", sessionCount: 1 }, NOW)).toBe("Branch main, worktree wt, 1 session");
  });

  it("names a lead with its role, member count and the state of the team", () => {
    expect(rowLabel(lead, NOW)).toBe("Plan the widget, team lead lead, 1 member, team needs you, claude sonnet, running, just now");
  });

  it("names a member by role, model, state and age", () => {
    expect(rowLabel(lead.children[0] as TreeNode, NOW)).toBe("backend, team member, codex gpt-5, needs you 1 request, 5m ago");
  });

  it("names a lone session by its title, model and state", () => {
    expect(rowLabel(branch.children[1] as TreeNode, NOW)).toBe("Fix login, claude sonnet, ready, 2h ago");
  });
});

describe("helpers", () => {
  it("takes the last folder of a path with either separator", () => {
    expect(folderName("/home/u/wt/")).toBe("wt");
    expect(folderName("C:\\work\\wt")).toBe("wt");
    expect(folderName("")).toBe("");
  });

  it("gives every row a unique key", () => {
    const tree = buildSidebarTree([
      item("a", { branch: "m" }),
      item("b", { branch: "m" }),
      item("c", { branch: "n", leadSessionId: "c" }),
      item("d", { branch: "n", leadSessionId: "c" }),
    ]);
    const all = keys(tree);
    expect(new Set(all).size).toBe(all.length);
  });
});
