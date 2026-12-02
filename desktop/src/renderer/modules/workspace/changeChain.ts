// The change chains of the workspace dialogs (DA-E19, DA-E20). A chain is a
// list of steps run one after another; every step is a compare-and-swap on the
// hash the step before it returned, and the first failure stops the chain with
// what had succeeded kept. The dialog holds the last good workspace as its
// baseline, so a retry plans again from the baseline and the current rows:
// a step that already succeeded no longer differs, and is not sent twice.

import { classifyWorkspaceError, type PutRootInput, type UpdateRootInput, type WorkspaceActions, type WorkspaceDetailVM, WorkspaceFailure } from "../../data";
import { type FolderRow, rowEdited } from "./folderRows";

export type ChainStep =
  | { readonly kind: "create"; readonly name: string }
  | { readonly kind: "rename"; readonly name: string }
  | { readonly kind: "remove"; readonly rowKey: string; readonly name: string }
  | { readonly kind: "edit"; readonly rowKey: string; readonly input: UpdateRootInput }
  | { readonly kind: "add"; readonly rowKey: string; readonly input: PutRootInput };

/** Steps for a new workspace: create it once, then one add per new row in list order. */
export function planCreate(baseline: WorkspaceDetailVM | null, name: string, rows: readonly FolderRow[]): readonly ChainStep[] {
  const steps: ChainStep[] = baseline ? [] : [{ kind: "create", name: name.trim() }];
  for (const row of rows) {
    if (row.origin === "new") steps.push({ kind: "add", rowKey: row.key, input: { name: row.name.trim(), path: row.path, access: row.access } });
  }
  return steps;
}

/** Steps for Save, in the order the design fixes: rename, removes, edits, adds; list order inside each group. */
export function planSave(baseline: WorkspaceDetailVM, name: string, rows: readonly FolderRow[]): readonly ChainStep[] {
  const steps: ChainStep[] = [];
  const trimmed = name.trim();
  if (trimmed !== baseline.name) steps.push({ kind: "rename", name: trimmed });
  for (const row of rows) if (row.origin === "existing" && row.removal === "removed") steps.push({ kind: "remove", rowKey: row.key, name: row.savedName });
  for (const row of rows) {
    if (rowEdited(row))
      steps.push({ kind: "edit", rowKey: row.key, input: { name: row.savedName, newName: row.name.trim(), path: row.path, access: row.access } });
  }
  for (const row of rows) {
    if (row.origin === "new") steps.push({ kind: "add", rowKey: row.key, input: { name: row.name.trim(), path: row.path, access: row.access } });
  }
  return steps;
}

export interface ChainOutcome {
  /** The workspace after the last step that succeeded; `null` before a create succeeded. */
  readonly baseline: WorkspaceDetailVM | null;
  /** The steps that succeeded this run, in order. */
  readonly done: readonly ChainStep[];
  /** The step that failed and why; `null` when every step succeeded. */
  readonly failed: { readonly step: ChainStep; readonly failure: WorkspaceFailure } | null;
}

async function runStep(actions: WorkspaceActions, step: ChainStep, workspace: WorkspaceDetailVM | null): Promise<WorkspaceDetailVM> {
  if (step.kind === "create") return actions.createWorkspace(step.name);
  if (!workspace) throw new WorkspaceFailure("failed", "The workspace was not created");
  switch (step.kind) {
    case "rename":
      return actions.renameWorkspace(workspace.id, step.name, workspace.configHash);
    case "remove":
      return actions.removeRoot(workspace.id, step.name, workspace.configHash);
    case "edit":
      return actions.updateRoot(workspace.id, step.input, workspace.configHash);
    case "add":
      return actions.addRoot(workspace.id, step.input, workspace.configHash);
  }
}

/** Runs the steps in order from `baseline`. `onStep` sees each success as it lands. */
export async function runChain(
  actions: WorkspaceActions,
  baseline: WorkspaceDetailVM | null,
  steps: readonly ChainStep[],
  onStep?: (step: ChainStep, workspace: WorkspaceDetailVM) => void,
): Promise<ChainOutcome> {
  let current = baseline;
  const done: ChainStep[] = [];
  for (const step of steps) {
    try {
      current = await runStep(actions, step, current);
    } catch (error) {
      return { baseline: current, done, failed: { step, failure: classifyWorkspaceError(error) } };
    }
    done.push(step);
    onStep?.(step, current);
  }
  return { baseline: current, done, failed: null };
}

/** A succeeded step folded into the rows: an added row is now a root the host has, a removed one is gone, an edit is the saved state. */
export function applyStepToRows(rows: readonly FolderRow[], step: ChainStep): readonly FolderRow[] {
  switch (step.kind) {
    case "create":
    case "rename":
      return rows;
    case "remove":
      return rows.filter((row) => row.key !== step.rowKey);
    case "edit":
      return rows.map((row) =>
        row.key === step.rowKey ? { ...row, savedName: step.input.newName, name: step.input.newName, savedAccess: step.input.access, error: null } : row,
      );
    case "add":
      return rows.map((row) =>
        row.key === step.rowKey
          ? { ...row, origin: "existing", savedName: step.input.name, name: step.input.name, savedAccess: step.input.access, error: null }
          : row,
      );
  }
}

/** The row a failed step belongs to, or null when it belongs to the name field. */
export const failedRowKey = (step: ChainStep): string | null => (step.kind === "remove" || step.kind === "edit" || step.kind === "add" ? step.rowKey : null);
