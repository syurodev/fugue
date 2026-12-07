// "Delete" of the reference dialog. Fugue never deletes an entry (WM-07): the
// entry is marked invalid with a reason and stays in its history.

import { useState } from "react";
import { Banner, Dialog, Textarea } from "../../../kit";
import { type MemoryEntryVM, MemoryFailure, memoryFailureText, rowTitle, useMemoryCall } from "../../data";

export interface InvalidateDialogProps {
  readonly workspaceId: string;
  readonly entry: MemoryEntryVM;
  readonly onClose: () => void;
  readonly onInvalidated: (entry: MemoryEntryVM) => void;
}

export function InvalidateDialog({ workspaceId, entry, onClose, onInvalidated }: InvalidateDialogProps) {
  const [reason, setReason] = useState("");
  const [error, setError] = useState<string | null>(null);
  const call = useMemoryCall((a, text: string) => a.invalidate(workspaceId, entry, text));
  const trimmed = reason.trim();

  const confirm = async () => {
    setError(null);
    try {
      onInvalidated(await call.write(trimmed));
    } catch (e) {
      setError(memoryFailureText(e instanceof MemoryFailure ? e : new MemoryFailure("failed")));
    }
  };

  return (
    <Dialog
      open
      variant="confirm"
      title="Invalidate this entry?"
      description={`“${rowTitle(entry)}” will no longer be offered to agents or found by search. Nothing is deleted: its history stays, and you can restore a revision later.`}
      primaryLabel="Invalidate entry"
      primaryDisabled={trimmed === ""}
      busy={call.isPending}
      onPrimary={() => void confirm()}
      onOpenChange={(open) => !open && onClose()}
    >
      <div className="flex flex-col gap-md pb-md">
        {error ? <Banner kind="danger" message={error} /> : null}
        <label htmlFor="memory-invalidate-reason" className="text-label text-fg">
          Reason
        </label>
        <Textarea
          id="memory-invalidate-reason"
          rows={3}
          placeholder="Why is this entry no longer true?"
          value={reason}
          onChange={(e) => setReason(e.target.value)}
        />
      </div>
    </Dialog>
  );
}
