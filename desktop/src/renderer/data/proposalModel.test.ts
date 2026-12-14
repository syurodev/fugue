import { describe, expect, it } from "vitest";
import {
  addTask,
  addTeamWorkItem,
  baseEdited,
  budgetOf,
  editsOf,
  effectiveBase,
  effectiveTaskRepo,
  effectiveTaskWorkItem,
  effectiveTeamWorkItems,
  initialDraft,
  nodeEdited,
  offers,
  parseWorkItemInput,
  primaryNodes,
  proposalAnswer,
  proposalWarnings,
  proposedAgentCount,
  removeAdded,
  removeTeamWorkItem,
  repoBlockMessage,
  repoChoices,
  resolveWorkItemChip,
  restoreTeamWorkItem,
  roleProfileLine,
  scopesOverlap,
  setBase,
  setEffort,
  setModel,
  setTaskRepo,
  setTaskWorkItem,
  tasksMissingRepo,
  teamWorkItemEntries,
  teamWorkItemsEdited,
  toggleRemoved,
} from "./proposalModel";
import type { TaskNodeVM, TeamViewVM } from "./teamTypes";
import type { PendingInteractionVM } from "./types";

const node = (local: string, extra: Partial<TaskNodeVM> = {}): TaskNodeVM => ({
  taskId: `team-1.${local}`,
  parentTaskId: local === "lead" ? "" : "team-1.lead",
  retryOf: "",
  followUpOf: "",
  followUpMode: "",
  followUpReason: "",
  attempt: 1,
  hierarchyRole: local === "lead" ? "lead" : "member",
  catalogRole: local === "lead" ? "" : local,
  vendor: "claude",
  model: "opus",
  accountId: "",
  state: "proposed",
  failureCode: "",
  sessionId: "",
  goal: `goal ${local}`,
  writeScope: [],
  dependsOn: [],
  lastChannelSeq: 0,
  elapsedMs: 0,
  name: "",
  usage: null,
  tools: [],
  startedAtMs: 0,
  endedAtMs: 0,
  toolSpans: [],
  toolCallCount: 0,
  workItem: null,
  repo: "",
  effort: "",
  permission: "",
  ...extra,
});

const VIEW: TeamViewVM = {
  summary: {
    teamId: "team-1",
    workspaceId: "w1",
    sessionId: "s1",
    state: "proposed",
    waitingReason: "",
    taskCount: 4,
    runningCount: 0,
    askingCount: 0,
    failedCount: 0,
    lastSeq: 1,
    updatedAtMs: 0,
  },
  vaultLocked: false,
  title: "Ship it",
  brief: "brief",
  budget: { maxAgents: 6, maxDurationSeconds: 3600 },
  pendingRequestId: "req-1",
  tasks: [
    node("lead"),
    node("api", { writeScope: ["server/api/**"] }),
    node("ui", { vendor: "codex", model: "gpt-5", writeScope: ["web"] }),
    node("tests", { catalogRole: "api" }),
  ],
  diffText: "",
  diffTruncated: false,
  totalUsage: null,
  workItems: [],
  base: "",
  contextFiles: [],
  baseBranches: [],
  leadBranch: "",
  leadApprovalMode: "",
  leadPermissionMode: "",
  repoRequired: false,
  repos: [],
};

const REQUEST: PendingInteractionVM = {
  requestId: "req-1",
  incarnation: "inc-1",
  sessionId: "s1",
  tool: "fugue_team_propose",
  kind: "question",
  risk: "",
  envTag: "",
  summary: "Ship it",
  detail: "",
  body: "",
  offeredOutcomes: ["answered", "cancelled"],
  options: [],
  grantScopeLabel: "",
  questions: [
    {
      questionId: "decision",
      prompt: "Decide",
      header: "",
      options: [
        { id: "approve", label: "Approve", description: "" },
        { id: "approve_edited", label: "Approve with edits", description: "" },
        { id: "solo", label: "Work solo", description: "" },
        { id: "reject", label: "Reject", description: "" },
      ],
      multiSelect: false,
      allowText: true,
      secret: false,
    },
  ],
};

describe("proposal edits (DA-E07)", () => {
  it("starts unchanged: no edit document content, nothing to approve with edits", () => {
    const edits = editsOf(VIEW, initialDraft(VIEW));
    expect(edits.changed).toBe(false);
    expect(edits.valid).toBe(true);
    expect(edits.document).toEqual({ version: 1 });
  });

  it("changing a role's model and removing a node produce the host's edit document with plan-local ids", () => {
    let draft = initialDraft(VIEW);
    draft = setModel(draft, "ui", "gpt-5-mini");
    draft = toggleRemoved(draft, "api");
    const edits = editsOf(VIEW, draft);
    expect(edits.changed).toBe(true);
    expect(edits.document).toEqual({ version: 1, roles: [{ name: "ui", model: "gpt-5-mini" }], remove_tasks: ["api"] });
  });

  it("reverting an edit makes the card unchanged again, and a removal can be undone", () => {
    let draft = setModel(initialDraft(VIEW), "ui", "other");
    draft = setModel(draft, "ui", "gpt-5");
    draft = toggleRemoved(toggleRemoved(draft, "api"), "api");
    expect(editsOf(VIEW, draft).changed).toBe(false);
  });

  it("refuses an empty model and says which role", () => {
    const edits = editsOf(VIEW, setModel(initialDraft(VIEW), "ui", "   "));
    expect(edits.valid).toBe(false);
    expect(edits.problem).toContain("ui");
  });

  it("adds a task under the lead with a plan-local id that avoids proposed ids, and removes it again", () => {
    let draft = addTask(initialDraft(VIEW), VIEW, "docs", "  Write docs ");
    draft = addTask(draft, VIEW, "docs", "More");
    expect(draft.added.map((a) => a.id)).toEqual(["added-1", "added-2"]);
    expect(draft.added[0]).toMatchObject({ parentTaskId: "lead", teamRole: "member", role: "docs", goal: "Write docs", writeScope: [], deliverable: "report" });
    expect(editsOf(VIEW, draft).document.add_tasks?.[0]).toMatchObject({ id: "added-1", parent_task_id: "lead", write_scope: [] });
    expect(removeAdded(draft, "added-1").added.map((a) => a.id)).toEqual(["added-2"]);
    const taken = { ...VIEW, tasks: [...VIEW.tasks, node("added-1")] };
    expect(addTask(initialDraft(taken), taken, "docs", "x").added[0]?.id).toBe("added-2");
    expect(addTask(initialDraft(VIEW), VIEW, "", "x").added).toHaveLength(0);
    expect(addTask(initialDraft(VIEW), VIEW, "docs", "  ").added).toHaveLength(0);
  });

  it("edits the budget inside the host's limits and omits a field left at the default", () => {
    const draft = { ...initialDraft(VIEW), maxAgents: "8", deadlineSeconds: "" };
    const edits = editsOf(VIEW, draft);
    expect(edits.document.team_budget).toEqual({ max_agents: 8 });
    expect(budgetOf({ ...draft, maxAgents: "65" }).valid).toBe(false);
    expect(budgetOf({ ...draft, deadlineSeconds: "604801" }).valid).toBe(false);
    expect(budgetOf({ ...draft, maxAgents: "-1" }).valid).toBe(false);
    expect(budgetOf({ ...draft, maxAgents: "1.5" }).valid).toBe(false);
    expect(editsOf(VIEW, { ...draft, maxAgents: "99" }).valid).toBe(false);
    expect(budgetOf({ ...draft, maxAgents: "64", deadlineSeconds: "604800" }).valid).toBe(true);
  });

  it("marks a node edited when its role's model changed or it is removed, and lets the first node of a role edit the model", () => {
    const draft = setModel(toggleRemoved(initialDraft(VIEW), "ui"), "api", "sonnet");
    const api = VIEW.tasks[1] as TaskNodeVM;
    const tests = VIEW.tasks[3] as TaskNodeVM;
    const ui = VIEW.tasks[2] as TaskNodeVM;
    expect(nodeEdited(VIEW, draft, api)).toBe(true);
    expect(nodeEdited(VIEW, draft, tests)).toBe(true); // shares the api role
    expect(nodeEdited(VIEW, draft, ui)).toBe(true); // removed
    expect(nodeEdited(VIEW, initialDraft(VIEW), api)).toBe(false);
    expect([...primaryNodes(VIEW, initialDraft(VIEW))]).toEqual(["team-1.api", "team-1.ui"]);
    expect(proposedAgentCount(VIEW, draft)).toBe(2);
  });
});

describe("the answer the host receives (DA-E07)", () => {
  it("approves with the edit document in the decision question's text", () => {
    const edits = editsOf(VIEW, setModel(initialDraft(VIEW), "ui", "gpt-5-mini"));
    const answer = proposalAnswer(REQUEST, "approve_edited", "ignored note", edits);
    expect(answer).toEqual({
      requestId: "req-1",
      incarnation: "inc-1",
      outcome: "answered",
      answers: [{ questionId: "decision", optionIds: ["approve_edited"], text: JSON.stringify({ version: 1, roles: [{ name: "ui", model: "gpt-5-mini" }] }) }],
    });
  });

  it("approves unchanged with empty text, and carries the note for work solo and reject", () => {
    expect(proposalAnswer(REQUEST, "approve", "note", null)?.answers?.[0]).toEqual({ questionId: "decision", optionIds: ["approve"], text: "" });
    expect(proposalAnswer(REQUEST, "solo", "do it yourself", null)?.answers?.[0]?.text).toBe("do it yourself");
    expect(proposalAnswer(REQUEST, "reject", "no", null)?.answers?.[0]?.optionIds).toEqual(["reject"]);
  });

  it("sends nothing for an edited approval without edits or with invalid ones, an over-long note, or an option the host did not offer", () => {
    const none = editsOf(VIEW, initialDraft(VIEW));
    const bad = editsOf(VIEW, setModel(initialDraft(VIEW), "ui", ""));
    expect(proposalAnswer(REQUEST, "approve_edited", "", none)).toBeNull();
    expect(proposalAnswer(REQUEST, "approve_edited", "", bad)).toBeNull();
    expect(proposalAnswer(REQUEST, "approve_edited", "", null)).toBeNull();
    expect(proposalAnswer(REQUEST, "reject", "x".repeat(4097), null)).toBeNull();
    const withoutSolo = { ...REQUEST, questions: [{ ...(REQUEST.questions[0] as PendingInteractionVM["questions"][number]), options: [] }] };
    expect(proposalAnswer(withoutSolo, "solo", "", null)).toBeNull();
    expect(offers(withoutSolo, "approve")).toBe(false);
    expect(offers(REQUEST, "solo")).toBe(true);
  });
});

describe("warnings", () => {
  const base = { view: VIEW, draft: initialDraft(VIEW), catalogRoles: new Set(["api", "ui"]), modelsByVendor: new Map([["claude", new Set(["opus"])]]) };

  it("flags a role missing from the catalog, a model the vendor does not list and overlapping write scopes", () => {
    const view = { ...VIEW, tasks: [...VIEW.tasks, node("db", { writeScope: ["server/api/db"] })] };
    const warnings = proposalWarnings({ ...base, view, catalogRoles: new Set(["api"]), modelsByVendor: new Map([["claude", new Set(["sonnet"])]]) });
    expect(warnings.filter((w) => w.kind === "new_role").map((w) => w.taskId)).toEqual(["team-1.ui", "team-1.db"]);
    expect(warnings.filter((w) => w.kind === "model_unavailable").map((w) => w.taskId)).toContain("team-1.api");
    expect(warnings.filter((w) => w.kind === "model_unavailable").map((w) => w.taskId)).not.toContain("team-1.ui"); // codex has no known list
    expect(
      warnings
        .filter((w) => w.kind === "overlap")
        .map((w) => w.taskId)
        .sort(),
    ).toEqual(["team-1.api", "team-1.db"]);
  });

  it("says nothing about roles while the catalog is unknown, and ignores a removed node and the edited model", () => {
    expect(proposalWarnings({ ...base, catalogRoles: null }).filter((w) => w.kind === "new_role")).toEqual([]);
    const view = { ...VIEW, tasks: [...VIEW.tasks, node("db", { writeScope: ["server/api/db"] })] };
    expect(proposalWarnings({ ...base, view, draft: toggleRemoved(initialDraft(view), "db") }).filter((w) => w.kind === "overlap")).toEqual([]);
    const fixed = proposalWarnings({ ...base, draft: setModel(initialDraft(VIEW), "api", "opus") });
    expect(fixed.filter((w) => w.kind === "model_unavailable")).toEqual([]);
    expect(
      proposalWarnings({ ...base, draft: setModel(initialDraft(VIEW), "api", "retired") }).filter((w) => w.kind === "model_unavailable").length,
    ).toBeGreaterThan(0);
  });

  it("calls scopes overlapping when equal or nested, not when siblings", () => {
    expect(scopesOverlap("src/a", "src/a")).toBe(true);
    expect(scopesOverlap("src", "src/a/b.ts")).toBe(true);
    expect(scopesOverlap("src/**", "src/a")).toBe(true);
    expect(scopesOverlap("src/a", "src/ab")).toBe(false);
    expect(scopesOverlap("web", "server")).toBe(false);
    expect(scopesOverlap("**", "anything")).toBe(true);
    expect(scopesOverlap("", "x")).toBe(false);
  });
});

describe("work item chips on proposal (TH-12)", () => {
  const withItems: TeamViewVM = {
    ...VIEW,
    workItems: [
      { key: "PROJ-1", kind: "jira", statusCategory: "in_progress", title: "Ship team links", unknownProject: false, unresolvable: false },
      { key: "UNK-9", kind: "jira", statusCategory: "", title: "", unknownProject: true, unresolvable: false },
    ],
    tasks: [
      node("lead"),
      node("api", {
        writeScope: ["server/api/**"],
        workItem: { key: "PROJ-2", kind: "jira", statusCategory: "todo", title: "API work", unknownProject: false, unresolvable: false },
      }),
      node("ui", { vendor: "codex", model: "gpt-5", writeScope: ["web"] }),
    ],
  };

  it("adds, removes, and clears team work items, reverting cleanly when back to original", () => {
    let draft = initialDraft(withItems);
    expect(effectiveTeamWorkItems(withItems, draft)).toEqual(["PROJ-1", "UNK-9"]);

    draft = removeTeamWorkItem(withItems, draft, "UNK-9");
    expect(effectiveTeamWorkItems(withItems, draft)).toEqual(["PROJ-1"]);
    expect(editsOf(withItems, draft).changed).toBe(true);
    expect(editsOf(withItems, draft).document.work_items).toEqual(["PROJ-1"]);

    // Clearing all team items sends an explicit empty work_items array so the host clears them.
    const cleared = removeTeamWorkItem(withItems, draft, "PROJ-1");
    expect(editsOf(withItems, cleared).changed).toBe(true);
    expect(editsOf(withItems, cleared).document.work_items).toEqual([]);

    // Re-adding UNK-9 in the original order reverts changed to false.
    const reverted = addTeamWorkItem(withItems, draft, "unk-9");
    expect(editsOf(withItems, reverted).changed).toBe(false);
    expect(editsOf(withItems, reverted).document.work_items).toBeUndefined();
  });

  it("tracks removed original team work items for undo and drops removed newly added items", () => {
    let draft = initialDraft(withItems);
    expect(teamWorkItemsEdited(withItems, draft)).toBe(false);
    expect(teamWorkItemEntries(withItems, draft)).toEqual([
      { key: "PROJ-1", removed: false },
      { key: "UNK-9", removed: false },
    ]);

    // Removing an original item keeps it visible as removed with Edited state.
    draft = removeTeamWorkItem(withItems, draft, "PROJ-1");
    expect(teamWorkItemsEdited(withItems, draft)).toBe(true);
    expect(teamWorkItemEntries(withItems, draft)).toEqual([
      { key: "PROJ-1", removed: true },
      { key: "UNK-9", removed: false },
    ]);

    // Adding a new item puts it after the original items; removing it drops it completely.
    draft = addTeamWorkItem(withItems, draft, "F-1");
    expect(teamWorkItemEntries(withItems, draft)).toEqual([
      { key: "PROJ-1", removed: true },
      { key: "UNK-9", removed: false },
      { key: "F-1", removed: false },
    ]);
    draft = removeTeamWorkItem(withItems, draft, "F-1");
    expect(teamWorkItemEntries(withItems, draft)).toEqual([
      { key: "PROJ-1", removed: true },
      { key: "UNK-9", removed: false },
    ]);

    // Undoing PROJ-1 restores its original order and clears Edited.
    draft = restoreTeamWorkItem(withItems, draft, "PROJ-1");
    expect(teamWorkItemsEdited(withItems, draft)).toBe(false);
    expect(teamWorkItemEntries(withItems, draft)).toEqual([
      { key: "PROJ-1", removed: false },
      { key: "UNK-9", removed: false },
    ]);
  });

  it("sets, clears, and reverts per-task work items and skips removed tasks", () => {
    let draft = initialDraft(withItems);
    expect(effectiveTaskWorkItem(withItems, draft, "api")).toBe("PROJ-2");

    draft = setTaskWorkItem(withItems, draft, "ui", "proj-3");
    draft = setTaskWorkItem(withItems, draft, "api", "");
    expect(nodeEdited(withItems, draft, withItems.tasks[1] as TaskNodeVM)).toBe(true);
    expect(editsOf(withItems, draft).document.task_work_items).toEqual([{ task_id: "api" }, { task_id: "ui", work_item: "PROJ-3" }]);

    // Removing ui drops its task_work_items edit so the host does not reject an edit for a removed task.
    const withRemoved = toggleRemoved(draft, "ui");
    expect(editsOf(withItems, withRemoved).document.task_work_items).toEqual([{ task_id: "api" }]);

    // Reverting api back to PROJ-2 removes its edit.
    const reverted = setTaskWorkItem(withItems, setTaskWorkItem(withItems, draft, "api", "PROJ-2"), "ui", "");
    expect(editsOf(withItems, reverted).changed).toBe(false);
  });

  it("parses Jira keys, local keys, and browse URLs and resolves chip metadata", () => {
    expect(parseWorkItemInput("proj-42")).toEqual({ kind: "key", key: "PROJ-42" });
    expect(parseWorkItemInput("F-1")).toEqual({ kind: "key", key: "F-1" });
    expect(parseWorkItemInput("f-1")).toEqual({ kind: "key", key: "F-1" });
    expect(parseWorkItemInput("F-0")).toBeNull();
    expect(parseWorkItemInput("F-01")).toBeNull();
    expect(parseWorkItemInput("F-12345678")).toBeNull();
    expect(parseWorkItemInput("https://acme.atlassian.net/browse/PROJ-99")).toEqual({
      kind: "url",
      url: "https://acme.atlassian.net/browse/PROJ-99",
      key: "PROJ-99",
    });
    expect(parseWorkItemInput("not a key")).toBeNull();

    const known = new Map([
      [
        "PROJ-9",
        {
          itemId: "i9",
          workspaceId: "w1",
          kind: "jira" as const,
          externalKey: "PROJ-9",
          externalSite: "acme.atlassian.net",
          boardKey: "",
          key: "PROJ-9",
          title: "Known title",
          statusCategory: "done" as const,
          archivedAtMs: null,
          revision: 1,
          createdAtMs: 0,
          updatedAtMs: 0,
          vaultLocked: false,
          snapshot: null,
          pullRequests: [],
        },
      ],
    ]);
    expect(resolveWorkItemChip("UNK-9", withItems, known).unknownProject).toBe(true);
    expect(resolveWorkItemChip("PROJ-9", withItems, known)).toEqual({
      key: "PROJ-9",
      kind: "jira",
      statusCategory: "done",
      title: "Known title",
      unknownProject: false,
      unresolvable: false,
    });
    expect(resolveWorkItemChip("NEW-1", withItems, known)).toEqual({
      key: "NEW-1",
      kind: "",
      statusCategory: "",
      title: "",
      unknownProject: false,
      unresolvable: false,
    });
  });
});

describe("role effort (FUG-219)", () => {
  const withEffort: TeamViewVM = {
    ...VIEW,
    tasks: [node("lead"), node("api", { effort: "high" }), node("ui", { vendor: "codex", model: "gpt-5" })],
  };
  const LEVELS = ["low", "medium", "high"];

  it("starts from the proposed effort and sends nothing while it is unchanged", () => {
    const draft = initialDraft(withEffort);
    expect(draft.efforts).toEqual({ api: "high", ui: "" });
    expect(editsOf(withEffort, draft).document).toEqual({ version: 1 });
  });

  it("sends effort only for the role whose effort changed, and not the model", () => {
    const edits = editsOf(withEffort, setEffort(initialDraft(withEffort), "api", "low"));
    expect(edits.changed).toBe(true);
    expect(edits.document).toEqual({ version: 1, roles: [{ name: "api", effort: "low" }] });
  });

  it("sends model and effort together when both changed, and is unchanged again after reverting", () => {
    let draft = setEffort(setModel(initialDraft(withEffort), "api", "opus-2", LEVELS), "api", "medium");
    expect(editsOf(withEffort, draft).document).toEqual({ version: 1, roles: [{ name: "api", model: "opus-2", effort: "medium" }] });
    draft = setEffort(setModel(draft, "api", "opus", LEVELS), "api", "high");
    expect(editsOf(withEffort, draft).changed).toBe(false);
  });

  it("keeps the effort when the new model offers it, or when its levels are unknown", () => {
    expect(setModel(initialDraft(withEffort), "api", "sonnet", LEVELS).efforts.api).toBe("high");
    const unknown = setModel(initialDraft(withEffort), "api", "sonnet", null);
    expect(unknown.efforts.api).toBe("high");
    expect(unknown.effortNotes).toEqual({});
  });

  it("resets the effort and says so when the new model lacks it, then sends the explicit clear", () => {
    const draft = setModel(initialDraft(withEffort), "api", "mini", ["low"]);
    expect(draft.efforts.api).toBe("");
    expect(draft.effortNotes.api).toContain("high is not available for mini");
    const edits = editsOf(withEffort, draft);
    expect(edits.valid).toBe(true);
    expect(edits.document).toEqual({ version: 1, roles: [{ name: "api", model: "mini", clear_effort: true }] });
    expect(setEffort(draft, "api", "low").effortNotes).toEqual({});
  });

  it("sends clear_effort alone, never an effort word, when Auto is chosen on a role that had an effort", () => {
    const edits = editsOf(withEffort, setEffort(initialDraft(withEffort), "api", ""));
    expect(edits.valid).toBe(true);
    expect(edits.document).toEqual({ version: 1, roles: [{ name: "api", clear_effort: true }] });
    expect(JSON.stringify(edits.document)).not.toMatch(/"effort"/);
  });

  it("sends nothing for Auto on a role that had no effort", () => {
    expect(editsOf(withEffort, setEffort(initialDraft(withEffort), "ui", "")).document).toEqual({ version: 1 });
  });

  it("resets to the default for a model with no effort levels and marks the node edited", () => {
    const draft = setEffort(initialDraft(withEffort), "ui", "medium");
    const none = setModel(draft, "ui", "plain", []);
    expect(none.efforts.ui).toBe("");
    expect(editsOf(withEffort, none).document).toEqual({ version: 1, roles: [{ name: "ui", model: "plain" }] });
    const changed = setEffort(initialDraft(withEffort), "api", "low");
    const apiNode = withEffort.tasks[1] as TaskNodeVM;
    expect(nodeEdited(withEffort, changed, apiNode)).toBe(true);
    expect(nodeEdited(withEffort, initialDraft(withEffort), apiNode)).toBe(false);
  });

  it("warns when the chosen effort is not accepted by the vendor, and says nothing for an unknown vendor", () => {
    const base = { view: withEffort, draft: initialDraft(withEffort), catalogRoles: null, modelsByVendor: new Map() };
    const warn = proposalWarnings({ ...base, effortIdsByVendor: new Map([["claude", ["low"]]]) });
    expect(warn.filter((w) => w.kind === "effort_unsupported").map((w) => w.taskId)).toEqual(["team-1.api"]);
    expect(proposalWarnings({ ...base, effortIdsByVendor: new Map() }).filter((w) => w.kind === "effort_unsupported")).toEqual([]);
    expect(roleProfileLine("claude", "opus", "high")).toBe("claude / opus · high");
    expect(roleProfileLine("codex", "", "")).toBe("codex");
  });

  it("warns per model when the listing's levels for the chosen model exclude the effort (FUG-222)", () => {
    const base = { view: withEffort, draft: initialDraft(withEffort), catalogRoles: null, modelsByVendor: new Map() };
    const perModel = (_vendor: string, model: string) => (model === "opus" ? ["high"] : ["low"]);
    const warn = proposalWarnings({ ...base, effortIdsFor: perModel });
    expect(warn.filter((w) => w.kind === "effort_unsupported")).toEqual([]);
    const switched = proposalWarnings({ ...base, draft: setEffort(setModel(base.draft, "api", "sonnet"), "api", "high"), effortIdsFor: perModel });
    expect(switched.filter((w) => w.kind === "effort_unsupported").map((w) => w.taskId)).toEqual(["team-1.api"]);
    // An unknown answer (undefined) says nothing.
    expect(proposalWarnings({ ...base, effortIdsFor: () => undefined }).filter((w) => w.kind === "effort_unsupported")).toEqual([]);
  });

  it("resets the role's effort to the default when the per-model levels exclude it, and keeps it otherwise", () => {
    const levels = (model: string) => (model === "a" ? ["high"] : ["high", "medium"]);
    let draft = setEffort(initialDraft(withEffort), "api", "medium");
    draft = setModel(draft, "api", "a", levels("a"));
    expect(draft.efforts.api).toBe("");
    expect(draft.effortNotes.api).toContain("medium is not available for a");
    draft = setEffort(draft, "api", "medium");
    expect(setModel(draft, "api", "b", levels("b")).efforts.api).toBe("medium");
  });
});

describe("the team base branch (FUG-229)", () => {
  const baseView: TeamViewVM = { ...VIEW, base: "feat/kong-v1", baseBranches: ["main", "feat/kong-v1"], leadBranch: "main" };

  it("keeps the proposal's base and sends nothing until the owner picks another", () => {
    const draft = initialDraft(baseView);
    expect(effectiveBase(baseView, draft)).toBe("feat/kong-v1");
    expect(baseEdited(baseView, draft)).toBe(false);
    expect(editsOf(baseView, draft)).toMatchObject({ changed: false, document: { version: 1 } });
    expect(editsOf(baseView, setBase(draft, "feat/kong-v1")).changed).toBe(false);
  });

  it("sends the chosen base in the edit document, and the empty base to return to the lead's branch", () => {
    const edits = editsOf(baseView, setBase(initialDraft(baseView), "main"));
    expect(edits.changed).toBe(true);
    expect(edits.document).toEqual({ version: 1, base: "main" });
    expect(editsOf(baseView, setBase(initialDraft(baseView), "")).document).toEqual({ version: 1, base: "" });
  });
});

describe("the repository picker under a multi-repository root (FUG-220)", () => {
  const multi: TeamViewVM = {
    ...VIEW,
    repoRequired: true,
    repos: ["svc-a", "svc-b"],
    tasks: [node("lead"), node("api", { repo: "svc-a" }), node("ui"), node("tests", { catalogRole: "api", repo: "svc-a" })],
  };

  it("needs no repository, offers no picker and sends nothing for a root that is itself a repository", () => {
    const draft = addTask(initialDraft(VIEW), VIEW, "docs", "Write docs", "svc-a");
    expect(draft.added[0]?.repo).toBe("");
    expect(tasksMissingRepo(VIEW, draft)).toEqual([]);
    expect(repoBlockMessage(VIEW, draft)).toBe("");
    expect(JSON.stringify(editsOf(VIEW, draft).document)).not.toContain(`"repo"`);
    expect(setTaskRepo(VIEW, initialDraft(VIEW), "ui", "svc-a")).toEqual(initialDraft(VIEW));
  });

  it("blocks approval until every agent has a repository, and says how many are missing", () => {
    const draft = initialDraft(multi);
    expect(tasksMissingRepo(multi, draft)).toEqual(["ui"]);
    expect(repoBlockMessage(multi, draft)).toBe("Choose a repository for 1 agent before approving: the workspace folder is not a repository.");
    const unpicked: TeamViewVM = { ...multi, tasks: [node("lead"), node("api"), node("ui")] };
    expect(repoBlockMessage(unpicked, initialDraft(unpicked))).toContain("2 agents");
    expect(repoBlockMessage(multi, setTaskRepo(multi, draft, "ui", "svc-b"))).toBe("");
  });

  it("ignores the lead and a removed task when it looks for a missing repository", () => {
    expect(tasksMissingRepo(multi, toggleRemoved(initialDraft(multi), "ui"))).toEqual([]);
    expect(effectiveTaskRepo(multi, initialDraft(multi), "lead")).toBe("");
  });

  it("says no repository was found when the host listed none", () => {
    const empty: TeamViewVM = { ...multi, repos: [] };
    expect(repoBlockMessage(empty, initialDraft(empty))).toContain("found no repositories");
  });

  it("changes a task's repository only to a name the host listed, and sends it as a task_repos edit", () => {
    let draft = setTaskRepo(multi, initialDraft(multi), "api", "svc-b");
    expect(effectiveTaskRepo(multi, draft, "api")).toBe("svc-b");
    expect(nodeEdited(multi, draft, multi.tasks[1] as TaskNodeVM)).toBe(true);
    expect(editsOf(multi, draft).document.task_repos).toEqual([{ task_id: "api", repo: "svc-b" }]);
    expect(editsOf(multi, draft).changed).toBe(true);
    draft = setTaskRepo(multi, draft, "api", "svc-a");
    expect(draft.taskRepos).toEqual({});
    expect(editsOf(multi, draft).changed).toBe(false);
    for (const hostile of ["", "..", "../svc-a", "a/b", "/etc", "svc-c"]) {
      expect(setTaskRepo(multi, initialDraft(multi), "ui", hostile).taskRepos).toEqual({});
    }
  });

  it("does not send the repository edit of a removed task", () => {
    const draft = toggleRemoved(setTaskRepo(multi, initialDraft(multi), "ui", "svc-b"), "ui");
    expect(editsOf(multi, draft).document.task_repos).toBeUndefined();
  });

  it("adds an agent only with a listed repository and sends it in add_tasks", () => {
    const start = initialDraft(multi);
    expect(addTask(start, multi, "docs", "Write docs").added).toHaveLength(0);
    expect(addTask(start, multi, "docs", "Write docs", "svc-c").added).toHaveLength(0);
    expect(addTask(start, multi, "docs", "Write docs", "..").added).toHaveLength(0);
    const draft = addTask(start, multi, "docs", "Write docs", "svc-b");
    expect(draft.added[0]?.repo).toBe("svc-b");
    expect(editsOf(multi, draft).document.add_tasks?.[0]?.repo).toBe("svc-b");
    expect(tasksMissingRepo(multi, draft)).toEqual(["ui"]);
  });

  it("keeps a repository the proposal named outside the host's list selectable", () => {
    expect(repoChoices(multi, "group/svc")).toEqual(["group/svc", "svc-a", "svc-b"]);
    expect(repoChoices(multi, "svc-a")).toEqual(["svc-a", "svc-b"]);
    expect(repoChoices(multi, "")).toEqual(["svc-a", "svc-b"]);
  });
});
