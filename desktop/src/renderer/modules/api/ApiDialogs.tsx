// The dialogs of the API sidebar (FUG-351): confirm a delete, name a new folder and pick where a request moves to. Every name that
// came from a file renders through ServerText (plain text, hidden characters made visible).

import { useState } from "react";
import { Banner, Dialog, Select, ServerText, TextField } from "../../../kit";
import type { ApiRequestSummaryVM } from "../../data";
import { folderLabel, folderNameError, parentFolder, ROOT_FOLDER } from "./model/tree";

export function DeleteRequestDialog({
  request,
  onDelete,
  onClose,
}: {
  readonly request: ApiRequestSummaryVM;
  readonly onDelete: () => Promise<string | null>;
  readonly onClose: () => void;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      variant="confirm"
      title="Delete this request?"
      description="The request file is removed from the workspace. Anything that refers to it by path stops working."
      primaryLabel="Delete request"
      busy={busy}
      onPrimary={() => {
        setBusy(true);
        setError(null);
        void onDelete().then((problem) => {
          setBusy(false);
          if (problem === null) onClose();
          else setError(problem);
        });
      }}
      onCancel={onClose}
    >
      <div className="flex flex-col gap-md">
        <p className="m-0 text-body text-fg">
          <ServerText text={request.name} className="font-medium" />
        </p>
        {error ? <Banner kind="danger" message={error} /> : null}
      </div>
    </Dialog>
  );
}

export function NewFolderDialog({
  parent,
  siblings,
  onCreate,
  onClose,
}: {
  readonly parent: string;
  /** The lower-cased names of the folders already in the parent. */
  readonly siblings: ReadonlySet<string>;
  readonly onCreate: (name: string) => void;
  readonly onClose: () => void;
}) {
  const [name, setName] = useState("");
  const [shown, setShown] = useState(false);
  const error = folderNameError(name, siblings);
  const submit = () => {
    setShown(true);
    if (error === undefined) onCreate(name.trim());
  };
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title="New folder"
      description={`In ${folderLabel(parent)}. The folder exists on disk once a request is saved in it.`}
      primaryLabel="Create folder"
      primaryDisabled={shown && error !== undefined}
      onPrimary={submit}
      onCancel={onClose}
    >
      <TextField
        label="Folder name"
        value={name}
        onValueChange={setName}
        error={shown ? error : undefined}
        // Enter in a field that is mid-composition is the input method's, not a submit (Telex, IBus).
        onSubmit={submit}
      />
    </Dialog>
  );
}

export function MoveRequestDialog({
  request,
  folders,
  onMove,
  onClose,
}: {
  readonly request: ApiRequestSummaryVM;
  readonly folders: readonly string[];
  readonly onMove: (folder: string) => Promise<string | null>;
  readonly onClose: () => void;
}) {
  const current = parentFolder(request.path);
  const [target, setTarget] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const options = [ROOT_FOLDER, ...folders].filter((f) => f !== current).map((f) => ({ value: f, label: folderLabel(f) }));
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title="Move request"
      description="The request keeps its name and its id; only its file moves."
      primaryLabel="Move"
      busy={busy}
      primaryDisabled={target === null}
      onPrimary={() => {
        if (target === null) return;
        setBusy(true);
        setError(null);
        void onMove(target).then((problem) => {
          setBusy(false);
          if (problem === null) onClose();
          else setError(problem);
        });
      }}
      onCancel={onClose}
    >
      <div className="flex flex-col gap-md">
        <p className="m-0 text-body text-fg">
          <ServerText text={request.name} className="font-medium" />
        </p>
        <Select label="Move to" options={options} value={target} onValueChange={setTarget} placeholder="Choose a folder" block alignItemWithTrigger={false} />
        {error ? <Banner kind="danger" message={error} /> : null}
      </div>
    </Dialog>
  );
}
