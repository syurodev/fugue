// New workspace (DA-E19, §5.3.1): a name and a list of source folders. Create
// makes the workspace, then adds each row in order, each step on the hash the
// step before returned. A step that fails leaves the workspace and the roots
// already added in place, keeps the dialog open and puts the host's message on
// the failing row; Create again carries on from there.

import { FolderPlus } from "lucide-react";
import { useRef, useState } from "react";
import { Dialog, TextField } from "../../../kit";
import { checkWorkspaceName, classifyWorkspaceError, useHostData, type WorkspaceDetailVM } from "../../data";
import { applyStepToRows, failedRowKey, planCreate, runChain } from "./changeChain";
import { rowProblems } from "./folderRows";
import { SourceFoldersList } from "./SourceFoldersList";
import { useFolderRows } from "./useFolderRows";

export interface NewWorkspaceDialogProps {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  readonly pickFolder?: () => Promise<string | null>;
  /** The workspace now exists (created, all folders added or not). */
  readonly onCreated?: (workspaceId: string) => void;
}

export function NewWorkspaceDialog({ open, ...rest }: NewWorkspaceDialogProps) {
  return open ? <NewWorkspaceForm {...rest} open /> : null;
}

function NewWorkspaceForm({ onOpenChange, pickFolder, onCreated }: NewWorkspaceDialogProps) {
  const data = useHostData();
  const folders = useFolderRows(() => []);
  const [name, setName] = useState("");
  const [showErrors, setShowErrors] = useState(false);
  const [busy, setBusy] = useState(false);
  const [nameError, setNameError] = useState<string | null>(null);
  const [topError, setTopError] = useState<string | null>(null);
  const baseline = useRef<WorkspaceDetailVM | null>(null);
  const inFlight = useRef(false);

  const nameProblem = checkWorkspaceName(name);
  const problems = showErrors ? rowProblems(folders.rows) : [];

  const submit = async () => {
    if (inFlight.current) return;
    setShowErrors(true);
    if (nameProblem && baseline.current === null) return;
    if (rowProblems(folders.current()).length > 0) return;
    inFlight.current = true;
    setBusy(true);
    setNameError(null);
    setTopError(null);
    try {
      const steps = planCreate(baseline.current, name, folders.current());
      const outcome = await runChain(data.workspaces, baseline.current, steps, (step) => folders.update((rows) => applyStepToRows(rows, step)));
      baseline.current = outcome.baseline;
      if (!outcome.failed) {
        if (outcome.baseline) onCreated?.(outcome.baseline.id);
        onOpenChange(false);
        return;
      }
      const { step, failure } = outcome.failed;
      const rowKey = failedRowKey(step);
      if (rowKey) folders.update((rows) => rows.map((row) => (row.key === rowKey ? { ...row, error: failure.message } : row)));
      else if (step.kind === "create") setNameError(failure.message);
      else setTopError(failure.message);
    } catch (error) {
      setTopError(classifyWorkspaceError(error).message);
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  return (
    <Dialog
      open
      onOpenChange={onOpenChange}
      title="New workspace"
      description="Pick the folders this workspace can use."
      primaryLabel="Create workspace"
      onPrimary={() => void submit()}
      busy={busy}
      className="[--dialog-w:520px]"
    >
      <div className="flex flex-col gap-xl pb-md" data-part="new-workspace">
        <TextField
          label="Workspace name"
          placeholder="Workspace name"
          icon={<FolderPlus className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
          value={name}
          disabled={busy || baseline.current !== null}
          error={nameError ?? (showErrors && nameProblem ? nameProblem : undefined)}
          onValueChange={(value) => {
            setName(value);
            setNameError(null);
          }}
          onSubmit={() => void submit()}
        />
        {topError ? (
          <p role="alert" className="m-0 text-small text-status-danger">
            {topError}
          </p>
        ) : null}
        <SourceFoldersList rows={folders.rows} problems={problems} disabled={busy} pickFolder={pickFolder} {...folders.handlers} />
      </div>
    </Dialog>
  );
}
