import { describe, expect, it } from "vitest";
import {
  addTask,
  budgetOf,
  editsOf,
  initialDraft,
  nodeEdited,
  offers,
  primaryNodes,
  proposalAnswer,
  proposalWarnings,
  proposedAgentCount,
  removeAdded,
  scopesOverlap,
  setModel,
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
