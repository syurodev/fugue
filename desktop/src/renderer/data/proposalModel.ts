// The pure rules of the team proposal card (desktop-app §5.1, DA-E07): the
// draft the user edits, the versioned edit document the host accepts in the
// decision question's text field, the answer that carries it and the warnings
// Fugue shows beside a node. Task ids inside the edit document are plan-local
// (the team id prefix is cut); GetTeam returns the durable ids.

import type { TaskNodeVM, TeamViewVM } from "./teamTypes";
import type { AnswerInteractionInput, PendingInteractionVM } from "./types";

export const PROPOSAL_TOOL = "fugue_team_propose";
export const DECISION_QUESTION = "decision";

export type ProposalChoice = "approve" | "approve_edited" | "solo" | "reject";

/** Host limits of the budget fields (orchestration §11). */
export const MAX_AGENTS_LIMIT = 64;
export const MAX_DURATION_LIMIT_SECONDS = 604800;
/** interaction §4: a text answer is at most 16 KiB; a note at most 4 KiB. */
export const EDIT_DOCUMENT_MAX_BYTES = 16 * 1024;
export const NOTE_MAX_BYTES = 4 * 1024;

const encoder = new TextEncoder();
const byteLength = (text: string): number => encoder.encode(text).byteLength;

export interface AddedTask {
  readonly id: string;
  readonly parentTaskId: string;
  readonly teamRole: string;
  readonly role: string;
  readonly goal: string;
  readonly writeScope: readonly string[];
  readonly deliverable: string;
}

export interface ProposalDraft {
  /** The model chosen for each catalog role. */
  readonly models: Readonly<Record<string, string>>;
  /** Plan-local ids of removed tasks. */
  readonly removed: readonly string[];
  readonly added: readonly AddedTask[];
  /** Budget fields as typed; empty means the host default (0). */
  readonly maxAgents: string;
  readonly deadlineSeconds: string;
  readonly nextAdded: number;
}

export function localTaskId(teamId: string, taskId: string): string {
  return taskId.startsWith(`${teamId}.`) ? taskId.slice(teamId.length + 1) : taskId;
}

/** The first model each catalog role was proposed with. */
export function originalModels(tasks: readonly TaskNodeVM[]): Readonly<Record<string, string>> {
  const models: Record<string, string> = {};
  for (const t of tasks) if (t.catalogRole !== "" && !(t.catalogRole in models)) models[t.catalogRole] = t.model;
  return models;
}

export function initialDraft(view: TeamViewVM): ProposalDraft {
  const budget = view.budget;
  return {
    models: originalModels(view.tasks),
    removed: [],
    added: [],
    maxAgents: budget ? String(budget.maxAgents) : "",
    deadlineSeconds: budget ? String(budget.maxDurationSeconds) : "",
    nextAdded: 0,
  };
}

export function setModel(draft: ProposalDraft, role: string, model: string): ProposalDraft {
  return { ...draft, models: { ...draft.models, [role]: model } };
}

export function toggleRemoved(draft: ProposalDraft, id: string): ProposalDraft {
  return { ...draft, removed: draft.removed.includes(id) ? draft.removed.filter((r) => r !== id) : [...draft.removed, id] };
}

export function leadLocalId(view: TeamViewVM): string {
  const lead = view.tasks.find((t) => t.hierarchyRole === "lead");
  return lead ? localTaskId(view.summary.teamId, lead.taskId) : "";
}

/** Adds a task of `role` under the lead; its plan-local id never collides with a proposed one. */
export function addTask(draft: ProposalDraft, view: TeamViewVM, role: string, goal: string): ProposalDraft {
  const parent = leadLocalId(view);
  const trimmed = goal.trim();
  if (parent === "" || role === "" || trimmed === "") return draft;
  const taken = new Set(view.tasks.map((t) => localTaskId(view.summary.teamId, t.taskId)));
  let n = draft.nextAdded;
  let id = "";
  do {
    n += 1;
    id = `added-${n}`;
  } while (taken.has(id));
  const task: AddedTask = { id, parentTaskId: parent, teamRole: "member", role, goal: trimmed, writeScope: [], deliverable: "report" };
  return { ...draft, added: [...draft.added, task], nextAdded: n };
}

export function removeAdded(draft: ProposalDraft, id: string): ProposalDraft {
  return { ...draft, added: draft.added.filter((a) => a.id !== id) };
}

interface Budget {
  readonly maxAgents: number;
  readonly maxDurationSeconds: number;
}

function parseLimit(text: string, max: number): number | null {
  const t = text.trim();
  if (t === "") return 0;
  if (!/^\d+$/.test(t)) return null;
  const n = Number.parseInt(t, 10);
  return n <= max ? n : null;
}

export function budgetOf(draft: ProposalDraft): { readonly budget: Budget; readonly valid: boolean } {
  const agents = parseLimit(draft.maxAgents, MAX_AGENTS_LIMIT);
  const seconds = parseLimit(draft.deadlineSeconds, MAX_DURATION_LIMIT_SECONDS);
  return { budget: { maxAgents: agents ?? 0, maxDurationSeconds: seconds ?? 0 }, valid: agents !== null && seconds !== null };
}

/** The edit document of the host (`proposalEditSet` in the Gio client). Omitted parts are unchanged. */
export interface EditDocument {
  readonly version: 1;
  readonly roles?: readonly { readonly name: string; readonly model: string }[];
  readonly remove_tasks?: readonly string[];
  readonly add_tasks?: readonly {
    readonly id: string;
    readonly parent_task_id: string;
    readonly team_role: string;
    readonly role: string;
    readonly goal: string;
    readonly write_scope: readonly string[];
    readonly deliverable: string;
  }[];
  readonly team_budget?: { readonly max_agents?: number; readonly max_duration_seconds?: number };
}

export interface ProposalEdits {
  readonly document: EditDocument;
  /** Something differs from the proposal. */
  readonly changed: boolean;
  /** Every edited field is acceptable: no empty model, a budget inside its limits, a document under its cap. */
  readonly valid: boolean;
  readonly problem: string;
}

export function editsOf(view: TeamViewVM, draft: ProposalDraft): ProposalEdits {
  const original = originalModels(view.tasks);
  const roles: { name: string; model: string }[] = [];
  let problem = "";
  for (const name of Object.keys(draft.models).sort()) {
    const next = (draft.models[name] ?? "").trim();
    if (next === (original[name] ?? "")) continue;
    if (next === "") problem = `Choose a model for ${name}.`;
    else roles.push({ name, model: next });
  }
  const { budget, valid: budgetValid } = budgetOf(draft);
  if (!budgetValid) problem ||= "Max agents is 0–64 and the deadline 0–604800 seconds.";
  const base = view.budget ?? { maxAgents: 0, maxDurationSeconds: 0 };
  const budgetChanged = budget.maxAgents !== base.maxAgents || budget.maxDurationSeconds !== base.maxDurationSeconds;
  const removed = [...draft.removed].sort();
  const document: EditDocument = {
    version: 1,
    ...(roles.length > 0 ? { roles } : {}),
    ...(removed.length > 0 ? { remove_tasks: removed } : {}),
    ...(draft.added.length > 0
      ? {
          add_tasks: draft.added.map((a) => ({
            id: a.id,
            parent_task_id: a.parentTaskId,
            team_role: a.teamRole,
            role: a.role,
            goal: a.goal,
            write_scope: [...a.writeScope],
            deliverable: a.deliverable,
          })),
        }
      : {}),
    ...(budgetChanged && budgetValid
      ? {
          team_budget: {
            ...(budget.maxAgents > 0 ? { max_agents: budget.maxAgents } : {}),
            ...(budget.maxDurationSeconds > 0 ? { max_duration_seconds: budget.maxDurationSeconds } : {}),
          },
        }
      : {}),
  };
  const changed = roles.length + removed.length + draft.added.length > 0 || (budgetChanged && budgetValid);
  if (changed && byteLength(JSON.stringify(document)) > EDIT_DOCUMENT_MAX_BYTES) problem ||= "The edits are too large to send.";
  return { document, changed, valid: problem === "", problem };
}

/** The decision question's options say which buttons the host offers. */
export function offers(request: Pick<PendingInteractionVM, "questions">, choice: ProposalChoice): boolean {
  const q = request.questions.find((x) => x.questionId === DECISION_QUESTION);
  return q?.options.some((o) => o.id === choice) ?? false;
}

export function noteError(note: string): string | undefined {
  return byteLength(note) > NOTE_MAX_BYTES ? "The note is over 4 KiB." : undefined;
}

/**
 * The answer of DA-E07: the decision question with the chosen option, and in
 * its text the edit document for an approval with edits or the note for work
 * alone and reject. Returns null when the choice is not offered or the edits
 * cannot be sent.
 */
export function proposalAnswer(
  request: PendingInteractionVM,
  choice: ProposalChoice,
  note: string,
  edits: ProposalEdits | null,
): AnswerInteractionInput | null {
  if (!offers(request, choice)) return null;
  let text = "";
  if (choice === "approve_edited") {
    if (!edits?.changed || !edits.valid) return null;
    text = JSON.stringify(edits.document);
  } else if (choice === "solo" || choice === "reject") {
    if (noteError(note)) return null;
    text = note;
  }
  return {
    requestId: request.requestId,
    incarnation: request.incarnation,
    outcome: "answered",
    answers: [{ questionId: DECISION_QUESTION, optionIds: [choice], text }],
  };
}

export type WarningKind = "new_role" | "model_unavailable" | "overlap";

export interface ProposalWarning {
  readonly kind: WarningKind;
  readonly taskId: string;
  readonly message: string;
}

function trimScope(scope: string): string {
  return scope.replace(/(\/?\*{1,2})+$/, "").replace(/\/+$/, "");
}

/** Two write scopes overlap when they are equal or one is a directory prefix of the other; a bare `*` covers everything. */
export function scopesOverlap(a: string, b: string): boolean {
  const x = trimScope(a);
  const y = trimScope(b);
  if (x === "" || y === "") return a !== "" && b !== "";
  return x === y || x.startsWith(`${y}/`) || y.startsWith(`${x}/`);
}

export interface WarningInputs {
  readonly view: TeamViewVM;
  readonly draft: ProposalDraft;
  /** The roles of the workspace catalog; null while it is unknown, so no role is called new. */
  readonly catalogRoles: ReadonlySet<string> | null;
  /** The models each vendor lists; a vendor missing here has no known list, so none of its models is called unavailable. */
  readonly modelsByVendor: ReadonlyMap<string, ReadonlySet<string>>;
}

export function proposalWarnings({ view, draft, catalogRoles, modelsByVendor }: WarningInputs): readonly ProposalWarning[] {
  const out: ProposalWarning[] = [];
  const live = view.tasks.filter((t) => !draft.removed.includes(localTaskId(view.summary.teamId, t.taskId)));
  for (const t of live) {
    if (t.hierarchyRole === "lead") continue;
    if (catalogRoles && t.catalogRole !== "" && !catalogRoles.has(t.catalogRole)) {
      out.push({ kind: "new_role", taskId: t.taskId, message: `${t.catalogRole} is not in the role catalog.` });
    }
    const model = (draft.models[t.catalogRole] ?? t.model).trim();
    const listed = modelsByVendor.get(t.vendor);
    if (listed && model !== "" && !listed.has(model)) {
      out.push({ kind: "model_unavailable", taskId: t.taskId, message: `${model} is not offered by ${t.vendor}.` });
    }
  }
  for (let i = 0; i < live.length; i++) {
    for (let j = i + 1; j < live.length; j++) {
      const a = live[i];
      const b = live[j];
      if (!a || !b) continue;
      if (a.writeScope.some((x) => b.writeScope.some((y) => scopesOverlap(x, y)))) {
        out.push({ kind: "overlap", taskId: a.taskId, message: `Write scope overlaps ${b.catalogRole || b.taskId}.` });
        out.push({ kind: "overlap", taskId: b.taskId, message: `Write scope overlaps ${a.catalogRole || a.taskId}.` });
      }
    }
  }
  return out;
}

/** The agents a proposal would start: every kept task but the lead, plus the added ones. */
export function proposedAgentCount(view: TeamViewVM, draft: ProposalDraft): number {
  const kept = view.tasks.filter((t) => t.hierarchyRole !== "lead" && !draft.removed.includes(localTaskId(view.summary.teamId, t.taskId))).length;
  return kept + draft.added.length;
}

/** The first node of a role is the one that edits the role's model; later nodes of the role show it read-only. */
export function primaryNodes(view: TeamViewVM, draft: ProposalDraft): ReadonlySet<string> {
  const seen = new Set<string>();
  const primary = new Set<string>();
  for (const t of view.tasks) {
    if (draft.removed.includes(localTaskId(view.summary.teamId, t.taskId))) continue;
    if (t.catalogRole === "" || seen.has(t.catalogRole)) continue;
    seen.add(t.catalogRole);
    primary.add(t.taskId);
  }
  return primary;
}

/** Whether a node shows the "edited" marker: its role's model changed, or the task is removed. */
export function nodeEdited(view: TeamViewVM, draft: ProposalDraft, node: TaskNodeVM): boolean {
  const removed = draft.removed.includes(localTaskId(view.summary.teamId, node.taskId));
  const original = originalModels(view.tasks);
  const model = (draft.models[node.catalogRole] ?? "").trim();
  return removed || (node.catalogRole !== "" && model !== (original[node.catalogRole] ?? ""));
}
