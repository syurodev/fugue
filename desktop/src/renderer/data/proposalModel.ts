// The pure rules of the team proposal card (desktop-app §5.1, DA-E07): the
// draft the user edits, the versioned edit document the host accepts in the
// decision question's text field, the answer that carries it and the warnings
// Fugue shows beside a node. Task ids inside the edit document are plan-local
// (the team id prefix is cut); GetTeam returns the durable ids.

import type { TaskNodeVM, TeamViewVM, WorkItemChipVM } from "./teamTypes";
import type { AnswerInteractionInput, PendingInteractionVM } from "./types";
import type { WorkItemSummaryVM } from "./workitemsTypes";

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
  /** The repository picked for the task under a multi-repository root (FUG-220); "" otherwise. */
  readonly repo: string;
}

export interface ProposalDraft {
  /** The model chosen for each catalog role. */
  readonly models: Readonly<Record<string, string>>;
  /** The effort chosen for each catalog role; "" is the vendor default. */
  readonly efforts: Readonly<Record<string, string>>;
  /** Roles whose effort was reset by a model change, with the hint the card shows. */
  readonly effortNotes: Readonly<Record<string, string>>;
  /** Plan-local ids of removed tasks. */
  readonly removed: readonly string[];
  readonly added: readonly AddedTask[];
  /** Budget fields as typed; empty means the host default (0). */
  readonly maxAgents: string;
  readonly deadlineSeconds: string;
  readonly nextAdded: number;
  /** The team-level items (TH-12) as edited, normalized keys; null leaves the proposal's list unchanged and an empty list clears it. */
  readonly workItems: readonly string[] | null;
  /** Plan-local task id → the normalized key the user set for that task, "" clears it; only tasks the user changed appear. */
  readonly taskWorkItems: Readonly<Record<string, string>>;
  /** The base branch chosen on the card; null leaves the proposal's base, "" is the lead's own branch (FUG-229). */
  readonly base: string | null;
  /** Plan-local task id → the repository the user picked for that task; only tasks the user changed appear (FUG-220). */
  readonly taskRepos: Readonly<Record<string, string>>;
}

/** `vendor / model · effort`; the model and the effort are left out while empty. */
export function roleProfileLine(vendor: string, model: string, effort: string): string {
  return `${vendor}${model ? ` / ${model}` : ""}${effort ? ` · ${effort}` : ""}`;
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

/** The first effort each catalog role was proposed with. */
export function originalEfforts(tasks: readonly TaskNodeVM[]): Readonly<Record<string, string>> {
  const efforts: Record<string, string> = {};
  for (const t of tasks) if (t.catalogRole !== "" && !(t.catalogRole in efforts)) efforts[t.catalogRole] = t.effort;
  return efforts;
}

export function initialDraft(view: TeamViewVM): ProposalDraft {
  const budget = view.budget;
  return {
    models: originalModels(view.tasks),
    efforts: originalEfforts(view.tasks),
    effortNotes: {},
    removed: [],
    added: [],
    maxAgents: budget ? String(budget.maxAgents) : "",
    deadlineSeconds: budget ? String(budget.maxDurationSeconds) : "",
    nextAdded: 0,
    workItems: null,
    taskWorkItems: {},
    base: null,
    taskRepos: {},
  };
}

/** The base the team will start from: the owner's choice, else the proposal's; "" is the lead's own branch. */
export function effectiveBase(view: TeamViewVM, draft: ProposalDraft): string {
  return draft.base ?? view.base;
}

export function baseEdited(view: TeamViewVM, draft: ProposalDraft): boolean {
  return draft.base !== null && draft.base !== view.base;
}

export function setBase(draft: ProposalDraft, base: string): ProposalDraft {
  return { ...draft, base };
}

/**
 * Chooses the role's model. `effortIds` are the levels the new model offers
 * (null when unknown, which keeps the effort): an effort outside them resets to
 * the default with a hint, so the card never shows a level the model lacks.
 */
export function setModel(draft: ProposalDraft, role: string, model: string, effortIds: readonly string[] | null = null): ProposalDraft {
  const models = { ...draft.models, [role]: model };
  const effort = draft.efforts[role] ?? "";
  if (effortIds === null || effort === "" || effortIds.includes(effort)) {
    const { [role]: _cleared, ...effortNotes } = draft.effortNotes;
    return { ...draft, models, effortNotes };
  }
  const hint = `${effort} is not available for ${model || "the vendor default"}; effort reset to the default.`;
  return { ...draft, models, efforts: { ...draft.efforts, [role]: "" }, effortNotes: { ...draft.effortNotes, [role]: hint } };
}

export function setEffort(draft: ProposalDraft, role: string, effort: string): ProposalDraft {
  const { [role]: _cleared, ...effortNotes } = draft.effortNotes;
  return { ...draft, efforts: { ...draft.efforts, [role]: effort }, effortNotes };
}

export function toggleRemoved(draft: ProposalDraft, id: string): ProposalDraft {
  return { ...draft, removed: draft.removed.includes(id) ? draft.removed.filter((r) => r !== id) : [...draft.removed, id] };
}

export function leadLocalId(view: TeamViewVM): string {
  const lead = view.tasks.find((t) => t.hierarchyRole === "lead");
  return lead ? localTaskId(view.summary.teamId, lead.taskId) : "";
}

/** The repository a kept task will work in: the user's pick, else the proposal's. */
export function effectiveTaskRepo(view: TeamViewVM, draft: ProposalDraft, localId: string): string {
  if (localId in draft.taskRepos) return draft.taskRepos[localId] ?? "";
  return view.tasks.find((t) => localTaskId(view.summary.teamId, t.taskId) === localId)?.repo ?? "";
}

/** Picks the repository of a kept task. Only a name the host listed (or the proposal's own) is accepted; picking the proposal's value clears the edit. */
export function setTaskRepo(view: TeamViewVM, draft: ProposalDraft, localId: string, repo: string): ProposalDraft {
  const task = view.tasks.find((t) => localTaskId(view.summary.teamId, t.taskId) === localId);
  if (!task || task.hierarchyRole === "lead") return draft;
  if (repo === task.repo) {
    if (!(localId in draft.taskRepos)) return draft;
    const { [localId]: _cleared, ...rest } = draft.taskRepos;
    return { ...draft, taskRepos: rest };
  }
  if (!view.repoRequired || !view.repos.includes(repo)) return draft;
  return { ...draft, taskRepos: { ...draft.taskRepos, [localId]: repo } };
}

/** The names a repository picker offers: the host's list, plus the task's current repository when the proposal named one outside it. */
export function repoChoices(view: TeamViewVM, current: string): readonly string[] {
  return current !== "" && !view.repos.includes(current) ? [current, ...view.repos] : view.repos;
}

/** Plan-local ids of the agents that would start without a repository under a root that needs one. */
export function tasksMissingRepo(view: TeamViewVM, draft: ProposalDraft): readonly string[] {
  if (!view.repoRequired) return [];
  const missing: string[] = [];
  for (const t of view.tasks) {
    const id = localTaskId(view.summary.teamId, t.taskId);
    if (t.hierarchyRole === "lead" || draft.removed.includes(id)) continue;
    if (effectiveTaskRepo(view, draft, id) === "") missing.push(id);
  }
  for (const a of draft.added) if (a.repo === "") missing.push(a.id);
  return missing;
}

/** Why the card cannot be approved for want of a repository; "" when nothing is missing (FUG-220). */
export function repoBlockMessage(view: TeamViewVM, draft: ProposalDraft): string {
  const missing = tasksMissingRepo(view, draft).length;
  if (missing === 0) return "";
  if (view.repos.length === 0)
    return "The workspace folder is not a repository and the host found no repositories directly under it, so these agents cannot start.";
  return `Choose a repository for ${missing === 1 ? "1 agent" : `${missing} agents`} before approving: the workspace folder is not a repository.`;
}

/**
 * Adds a task of `role` under the lead; its plan-local id never collides with a
 * proposed one. Under a root that is not a repository the task needs a
 * repository the host listed, and nothing is added without one.
 */
export function addTask(draft: ProposalDraft, view: TeamViewVM, role: string, goal: string, repo = ""): ProposalDraft {
  const parent = leadLocalId(view);
  const trimmed = goal.trim();
  if (parent === "" || role === "" || trimmed === "") return draft;
  if (view.repoRequired && !view.repos.includes(repo)) return draft;
  const taken = new Set(view.tasks.map((t) => localTaskId(view.summary.teamId, t.taskId)));
  let n = draft.nextAdded;
  let id = "";
  do {
    n += 1;
    id = `added-${n}`;
  } while (taken.has(id));
  const task: AddedTask = {
    id,
    parentTaskId: parent,
    teamRole: "member",
    role,
    goal: trimmed,
    writeScope: [],
    deliverable: "report",
    repo: view.repoRequired ? repo : "",
  };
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
  readonly roles?: readonly { readonly name: string; readonly model?: string; readonly effort?: string; readonly clear_effort?: true }[];
  readonly remove_tasks?: readonly string[];
  readonly add_tasks?: readonly {
    readonly id: string;
    readonly parent_task_id: string;
    readonly team_role: string;
    readonly role: string;
    readonly goal: string;
    readonly write_scope: readonly string[];
    readonly deliverable: string;
    /** Set only under a root that is not a repository; the host maps it back to a repository it found. */
    readonly repo?: string;
  }[];
  readonly task_repos?: readonly { readonly task_id: string; readonly repo: string }[];
  readonly team_budget?: { readonly max_agents?: number; readonly max_duration_seconds?: number };
  readonly work_items?: readonly string[];
  readonly task_work_items?: readonly { readonly task_id: string; readonly work_item?: string }[];
  /** The base branch; "" returns to the lead's own branch. Omitted leaves the proposal's. */
  readonly base?: string;
}

export interface ProposalEdits {
  readonly document: EditDocument;
  /** Something differs from the proposal. */
  readonly changed: boolean;
  /** Every edited field is acceptable: no empty model, a budget inside its limits, a document under its cap. */
  readonly valid: boolean;
  readonly problem: string;
}

function sameStringList(a: readonly string[], b: readonly string[]): boolean {
  return a.length === b.length && a.every((v, i) => v === b[i]);
}

export function effectiveTeamWorkItems(view: TeamViewVM, draft: ProposalDraft): readonly string[] {
  return draft.workItems ?? view.workItems.map((w) => w.key);
}

export function teamWorkItemsEdited(view: TeamViewVM, draft: ProposalDraft): boolean {
  const orig = view.workItems.map((w) => w.key);
  return draft.workItems !== null && !sameStringList(draft.workItems, orig);
}

export interface TeamWorkItemEntry {
  readonly key: string;
  readonly removed: boolean;
}

/**
 * Team work items for display on the card: original items stay in place with
 * `removed: true` so the user can undo their removal, while newly added items
 * appear after them and disappear immediately if removed.
 */
export function teamWorkItemEntries(view: TeamViewVM, draft: ProposalDraft): readonly TeamWorkItemEntry[] {
  const active = effectiveTeamWorkItems(view, draft);
  const activeSet = new Set(active);
  const origSet = new Set(view.workItems.map((w) => w.key));
  const out: TeamWorkItemEntry[] = view.workItems.map((w) => ({
    key: w.key,
    removed: !activeSet.has(w.key),
  }));
  for (const key of active) {
    if (!origSet.has(key)) out.push({ key, removed: false });
  }
  return out;
}

export function effectiveTaskWorkItem(view: TeamViewVM, draft: ProposalDraft, localId: string): string {
  if (localId in draft.taskWorkItems) return draft.taskWorkItems[localId] ?? "";
  const task = view.tasks.find((t) => localTaskId(view.summary.teamId, t.taskId) === localId);
  return task?.workItem?.key ?? "";
}

export function restoreTeamWorkItem(view: TeamViewVM, draft: ProposalDraft, key: string): ProposalDraft {
  const normalized = key.trim().toUpperCase();
  if (normalized === "") return draft;
  const current = effectiveTeamWorkItems(view, draft);
  if (current.includes(normalized)) return draft;
  const orig = view.workItems.map((w) => w.key);
  const origSet = new Set(orig);
  const activeSet = new Set([...current, normalized]);
  const restoredOrig = orig.filter((k) => activeSet.has(k));
  const added = current.filter((k) => !origSet.has(k));
  const next = origSet.has(normalized) ? [...restoredOrig, ...added] : [...current, normalized];
  return { ...draft, workItems: sameStringList(next, orig) ? null : next };
}

export function addTeamWorkItem(view: TeamViewVM, draft: ProposalDraft, key: string): ProposalDraft {
  const normalized = key.trim().toUpperCase();
  if (normalized === "") return draft;
  const current = effectiveTeamWorkItems(view, draft);
  if (current.includes(normalized)) return draft;
  const orig = view.workItems.map((w) => w.key);
  if (orig.includes(normalized)) return restoreTeamWorkItem(view, draft, normalized);
  const next = [...current, normalized];
  return { ...draft, workItems: sameStringList(next, orig) ? null : next };
}

export function removeTeamWorkItem(view: TeamViewVM, draft: ProposalDraft, key: string): ProposalDraft {
  const normalized = key.trim().toUpperCase();
  const current = effectiveTeamWorkItems(view, draft);
  const next = current.filter((k) => k !== normalized);
  if (next.length === current.length) return draft;
  const orig = view.workItems.map((w) => w.key);
  return { ...draft, workItems: sameStringList(next, orig) ? null : next };
}

export function setTaskWorkItem(view: TeamViewVM, draft: ProposalDraft, localId: string, key: string): ProposalDraft {
  const normalized = key.trim().toUpperCase();
  const origTask = view.tasks.find((t) => localTaskId(view.summary.teamId, t.taskId) === localId);
  const origKey = origTask?.workItem?.key ?? "";
  if (normalized === origKey) {
    if (!(localId in draft.taskWorkItems)) return draft;
    const { [localId]: _removed, ...rest } = draft.taskWorkItems;
    return { ...draft, taskWorkItems: rest };
  }
  return { ...draft, taskWorkItems: { ...draft.taskWorkItems, [localId]: normalized } };
}

export type WorkItemInputReference = { readonly kind: "key"; readonly key: string } | { readonly kind: "url"; readonly url: string; readonly key: string };

const WORK_ITEM_KEY_PATTERN = /^[A-Z][A-Z0-9_]{1,9}-[1-9][0-9]{0,6}$/;
const LOCAL_WORK_ITEM_KEY_PATTERN = /^[A-Z][A-Z0-9]{0,5}-[1-9][0-9]{0,6}$/;

/** Reads `PROJ-123` (any case), a local key like `F-1`, or `https://<site>/browse/PROJ-123`; anything else is a plain search. */
export function parseWorkItemInput(input: string): WorkItemInputReference | null {
  const text = input.trim();
  if (text === "") return null;
  if (/^https:\/\//i.test(text)) {
    let url: URL;
    try {
      url = new URL(text);
    } catch {
      return null;
    }
    if (url.protocol !== "https:" || url.username !== "" || url.password !== "") return null;
    const match = /^\/browse\/([A-Za-z][A-Za-z0-9_]{1,9}-[1-9][0-9]{0,6})\/?$/.exec(url.pathname);
    return match?.[1] ? { kind: "url", url: text, key: match[1].toUpperCase() } : null;
  }
  const key = text.toUpperCase();
  return WORK_ITEM_KEY_PATTERN.test(key) || LOCAL_WORK_ITEM_KEY_PATTERN.test(key) ? { kind: "key", key } : null;
}

/** Resolves a work item chip from the proposal's own metadata or the workspace's known items. */
export function resolveWorkItemChip(key: string, view: TeamViewVM, knownByKey: ReadonlyMap<string, WorkItemSummaryVM>): WorkItemChipVM {
  const fromTeam = view.workItems.find((w) => w.key === key);
  if (fromTeam) return fromTeam;
  for (const t of view.tasks) {
    if (t.workItem?.key === key) return t.workItem;
  }
  const known = knownByKey.get(key);
  if (known) {
    return { key: known.key, kind: known.kind, statusCategory: known.statusCategory, title: known.title, unknownProject: false, unresolvable: false };
  }
  return { key, kind: "", statusCategory: "", title: "", unknownProject: false, unresolvable: false };
}

export function editsOf(view: TeamViewVM, draft: ProposalDraft): ProposalEdits {
  const original = originalModels(view.tasks);
  const originalEffort = originalEfforts(view.tasks);
  const roles: { name: string; model?: string; effort?: string; clear_effort?: true }[] = [];
  let problem = "";
  for (const name of [...new Set([...Object.keys(draft.models), ...Object.keys(draft.efforts)])].sort()) {
    const next = (draft.models[name] ?? original[name] ?? "").trim();
    const modelChanged = next !== (original[name] ?? "");
    const effort = (draft.efforts[name] ?? originalEffort[name] ?? "").trim();
    const effortChanged = effort !== (originalEffort[name] ?? "");
    if (modelChanged && next === "") problem = `Choose a model for ${name}.`;
    // An empty effort in an edit means "unchanged" to the host, so Auto on a role that had an effort is the explicit clear.
    else if (modelChanged || effortChanged) {
      const effortEdit = !effortChanged ? {} : effort === "" ? { clear_effort: true as const } : { effort };
      roles.push({ name, ...(modelChanged ? { model: next } : {}), ...effortEdit });
    }
  }
  const { budget, valid: budgetValid } = budgetOf(draft);
  if (!budgetValid) problem ||= "Max agents is 0–64 and the deadline 0–604800 seconds.";
  const base = view.budget ?? { maxAgents: 0, maxDurationSeconds: 0 };
  const budgetChanged = budget.maxAgents !== base.maxAgents || budget.maxDurationSeconds !== base.maxDurationSeconds;
  const removed = [...draft.removed].sort();
  const baseChanged = baseEdited(view, draft);
  const origWorkItems = view.workItems.map((w) => w.key);
  const workItemsChanged = draft.workItems !== null && !sameStringList(draft.workItems, origWorkItems);
  const taskWorkItems: { task_id: string; work_item?: string }[] = [];
  for (const taskId of Object.keys(draft.taskWorkItems).sort()) {
    if (removed.includes(taskId)) continue;
    const origTask = view.tasks.find((t) => localTaskId(view.summary.teamId, t.taskId) === taskId);
    const origKey = origTask?.workItem?.key ?? "";
    const nextKey = draft.taskWorkItems[taskId] ?? "";
    if (nextKey === origKey) continue;
    taskWorkItems.push(nextKey !== "" ? { task_id: taskId, work_item: nextKey } : { task_id: taskId });
  }
  const taskRepos: { task_id: string; repo: string }[] = [];
  for (const taskId of Object.keys(draft.taskRepos).sort()) {
    const repo = draft.taskRepos[taskId] ?? "";
    if (removed.includes(taskId) || repo === "") continue;
    const origRepo = view.tasks.find((t) => localTaskId(view.summary.teamId, t.taskId) === taskId)?.repo ?? "";
    if (repo !== origRepo) taskRepos.push({ task_id: taskId, repo });
  }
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
            ...(a.repo !== "" ? { repo: a.repo } : {}),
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
    ...(workItemsChanged && draft.workItems !== null ? { work_items: [...draft.workItems] } : {}),
    ...(taskWorkItems.length > 0 ? { task_work_items: taskWorkItems } : {}),
    ...(taskRepos.length > 0 ? { task_repos: taskRepos } : {}),
    ...(baseChanged && draft.base !== null ? { base: draft.base } : {}),
  };
  const changed =
    roles.length + removed.length + draft.added.length + taskWorkItems.length + taskRepos.length > 0 ||
    (budgetChanged && budgetValid) ||
    workItemsChanged ||
    baseChanged;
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

export type WarningKind = "new_role" | "model_unavailable" | "effort_unsupported" | "overlap";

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
  /** The effort ids each vendor accepts; a vendor missing here is unknown, so none of its efforts is called unsupported. */
  readonly effortIdsByVendor?: ReadonlyMap<string, readonly string[]>;
  /** The effort ids one vendor's model offers (the listing's levels, else the vendor's); undefined is unknown. Wins over `effortIdsByVendor`. */
  readonly effortIdsFor?: (vendor: string, model: string) => readonly string[] | undefined;
}

export function proposalWarnings({ view, draft, catalogRoles, modelsByVendor, effortIdsByVendor, effortIdsFor }: WarningInputs): readonly ProposalWarning[] {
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
    const effort = (draft.efforts[t.catalogRole] ?? t.effort).trim();
    const accepted = effortIdsFor ? effortIdsFor(t.vendor, model) : effortIdsByVendor?.get(t.vendor);
    if (accepted && effort !== "" && !accepted.includes(effort)) {
      out.push({ kind: "effort_unsupported", taskId: t.taskId, message: `${effort} effort is not supported for ${model || t.vendor}.` });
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

/** Whether a node shows the "edited" marker: its role's model changed, its work item changed, or the task is removed. */
export function nodeEdited(view: TeamViewVM, draft: ProposalDraft, node: TaskNodeVM): boolean {
  const localId = localTaskId(view.summary.teamId, node.taskId);
  const removed = draft.removed.includes(localId);
  const original = originalModels(view.tasks);
  const model = (draft.models[node.catalogRole] ?? "").trim();
  const effort = (draft.efforts[node.catalogRole] ?? "").trim();
  const taskWorkItemChanged = localId in draft.taskWorkItems && (draft.taskWorkItems[localId] ?? "") !== (node.workItem?.key ?? "");
  const taskRepoChanged = localId in draft.taskRepos && (draft.taskRepos[localId] ?? "") !== node.repo;
  return (
    removed ||
    taskWorkItemChanged ||
    taskRepoChanged ||
    (node.catalogRole !== "" && (model !== (original[node.catalogRole] ?? "") || effort !== (originalEfforts(view.tasks)[node.catalogRole] ?? "")))
  );
}
