// Delete workspace (§6.17 confirm): the name typed again arms the primary and
// the host refuses any other name anyway. The delete is a compare-and-swap on
// the hash read when the dialog opened.

import { useRef, useState } from "react";
import { Dialog, TextField } from "../../../kit";
import { classifyWorkspaceError, useHostData, useWorkspaceDetail } from "../../data";

export interface DeleteWorkspaceDialogProps {
  readonly workspaceId: string;
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
}

export function DeleteWorkspaceDialog({ workspaceId, open, onOpenChange }: DeleteWorkspaceDialogProps) {
  const detail = useWorkspaceDetail(workspaceId, open);
  if (!open || !detail.data) return null;
  return <DeleteForm workspaceId={workspaceId} name={detail.data.name} hash={detail.data.configHash} onOpenChange={onOpenChange} />;
}

function DeleteForm({
  workspaceId,
  name,
  hash,
  onOpenChange,
}: {
  readonly workspaceId: string;
  readonly name: string;
  readonly hash: string;
  readonly onOpenChange: (open: boolean) => void;
}) {
  const data = useHostData();
  const [typed, setTyped] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const inFlight = useRef(false);

  const confirm = async () => {
    if (inFlight.current || typed !== name) return;
    inFlight.current = true;
    setBusy(true);
    setError(null);
    try {
      await data.workspaces.deleteWorkspace(workspaceId, hash, typed);
      onOpenChange(false);
    } catch (failure) {
      setError(classifyWorkspaceError(failure).message);
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  return (
    <Dialog
      open
      variant="confirm"
      onOpenChange={onOpenChange}
      title="Delete workspace"
      description={`This removes ${name} and its configuration. Type its name to confirm.`}
      primaryLabel="Delete workspace"
      primaryDisabled={typed !== name}
      onPrimary={() => void confirm()}
      busy={busy}
    >
      <div className="flex flex-col gap-md pb-md" data-part="delete-workspace">
        <TextField
          label="Workspace name"
          placeholder={name}
          value={typed}
          disabled={busy}
          error={error ?? undefined}
          onValueChange={setTyped}
          onSubmit={() => void confirm()}
        />
      </div>
    </Dialog>
  );
}
