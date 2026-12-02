// The source folders list shared by New workspace and Workspace settings
// (§5.3.1, DA-E19, DA-E20): a flat list on the dialog surface under a
// "Folders" header, separated by hairlines. The picked path is data; the host
// enforces every root rule when a row is posted.

import { FolderOpen, FolderPlus, X } from "lucide-react";
import { useRef, useState } from "react";
import { Button, IconButton, Input, Select, Separator } from "../../../kit";
import type { RootAccess } from "../../data";
import { ACCESS_LABELS, type FolderRow, type RowProblem } from "./folderRows";
import { MiddleEllipsis } from "./MiddleEllipsis";

const ACCESS_OPTIONS = (["rw", "ro"] as const).map((value) => ({ value, label: ACCESS_LABELS[value] }));

export interface SourceFoldersListProps {
  readonly rows: readonly FolderRow[];
  /** Name problems per row; the dialog passes them only after the first submit attempt. */
  readonly problems: readonly RowProblem[];
  readonly disabled: boolean;
  /** Opens the operating system's folder chooser; absent when the host app has none (the path box then opens at once). */
  readonly pickFolder?: () => Promise<string | null>;
  /** Adds a row for the path; resolves with an error to show, or null. */
  readonly onAddPath: (path: string) => string | null;
  readonly onRename: (key: string, name: string) => void;
  readonly onAccess: (key: string, access: RootAccess) => void;
  readonly onRemove: (key: string) => void;
  readonly onConfirmRemove: (key: string) => void;
  readonly onKeep: (key: string) => void;
  readonly onUndo: (key: string) => void;
}

export function SourceFoldersList(props: SourceFoldersListProps) {
  const { rows, problems, disabled, pickFolder, onAddPath } = props;
  const [pathOpen, setPathOpen] = useState(pickFolder === undefined);
  const [pathText, setPathText] = useState("");
  const [pathError, setPathError] = useState<string | null>(null);
  const picking = useRef(false);

  const add = (path: string): boolean => {
    const error = onAddPath(path);
    setPathError(error);
    return error === null;
  };

  const pick = async () => {
    if (!pickFolder || picking.current) return;
    picking.current = true;
    try {
      const picked = await pickFolder();
      if (picked !== null) add(picked);
    } finally {
      picking.current = false;
    }
  };

  const submitPath = () => {
    if (add(pathText)) setPathText("");
  };

  return (
    <section aria-label="Folders" data-part="source-folders" className="flex flex-col">
      <h3 className="m-0 pb-sm text-label font-medium text-fg">Folders</h3>
      <Separator subtle />
      {rows.length === 0 ? (
        <p className="m-0 pt-md text-small text-fg-muted">Add a folder on this computer.</p>
      ) : (
        <ul className="m-0 flex list-none flex-col p-0">
          {rows.map((row) => (
            <li key={row.key} className="border-b border-border-subtle py-md">
              <FolderRowView {...props} row={row} problem={problems.find((p) => p.key === row.key)?.message} />
            </li>
          ))}
        </ul>
      )}
      <div className="flex items-center gap-md pt-md">
        {pickFolder ? (
          <Button
            size="sm"
            variant="secondary"
            disabled={disabled}
            onClick={() => void pick()}
            icon={<FolderPlus className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
          >
            Add folder…
          </Button>
        ) : null}
        {pickFolder ? (
          <Button size="sm" variant="link" disabled={disabled} onClick={() => setPathOpen((open) => !open)}>
            Enter a path
          </Button>
        ) : null}
      </div>
      {pathOpen ? (
        <div className="flex flex-col gap-xs pt-md">
          <div className="flex items-center gap-md">
            <Input
              aria-label="Folder path"
              placeholder="/absolute/path/to/folder"
              value={pathText}
              disabled={disabled}
              onValueChange={(value) => {
                setPathText(value);
                setPathError(null);
              }}
              onKeyDown={(event) => {
                if (event.key === "Enter" && !event.nativeEvent.isComposing) {
                  event.preventDefault();
                  submitPath();
                }
              }}
            />
            <Button size="sm" variant="secondary" disabled={disabled || pathText.trim() === ""} onClick={submitPath}>
              Add
            </Button>
          </div>
          {pickFolder === undefined ? <p className="m-0 text-small text-fg-muted">This computer has no folder chooser; enter the path of the folder.</p> : null}
        </div>
      ) : null}
      {pathError ? (
        <p role="alert" className="m-0 pt-xs text-small text-status-danger">
          {pathError}
        </p>
      ) : null}
    </section>
  );
}

interface RowViewProps extends SourceFoldersListProps {
  readonly row: FolderRow;
  readonly problem: string | undefined;
}

function FolderRowView({ row, problem, disabled, onRename, onAccess, onRemove, onConfirmRemove, onKeep, onUndo }: RowViewProps) {
  if (row.removal === "removed") {
    return (
      <div className="flex items-center justify-between gap-md" data-part="folder-row" data-removed="true">
        <span className="min-w-0 truncate text-small text-fg-muted">
          <s>{row.savedName}</s> will be removed when you save.
        </span>
        <Button size="xs" variant="link" disabled={disabled} onClick={() => onUndo(row.key)}>
          Undo
        </Button>
      </div>
    );
  }
  return (
    <div className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-md gap-y-xs" data-part="folder-row">
      <FolderOpen className="size-[var(--icon-md)] self-center text-icon-muted [grid-row:1/3]" strokeWidth={1.5} aria-hidden />
      <div className="flex items-center gap-md">
        <Input
          aria-label={`Name of ${row.path}`}
          value={row.name}
          disabled={disabled || row.removal === "confirming"}
          onValueChange={(value) => onRename(row.key, value)}
        />
        <Select
          className="w-[var(--menu-min-w)] shrink-0"
          block
          disabled={disabled || row.removal === "confirming"}
          value={row.access}
          options={ACCESS_OPTIONS}
          onValueChange={(next) => onAccess(row.key, next === "ro" ? "ro" : "rw")}
        />
        <IconButton
          size="xs"
          variant="ghost"
          label={`Remove ${row.name || row.path}`}
          disabled={disabled || row.removal === "confirming"}
          onClick={() => onRemove(row.key)}
          icon={<X className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
        />
      </div>
      <MiddleEllipsis text={row.path} className="px-lg text-small text-fg-muted" />
      {row.removal === "confirming" ? (
        <div
          role="alertdialog"
          aria-label={`Remove ${row.savedName}?`}
          className="col-start-2 flex flex-col gap-sm rounded-md bg-danger-soft p-md"
          data-part="remove-confirm"
        >
          <p className="m-0 text-small text-danger-fg">
            Remove {row.savedName}? Sessions stop reaching the folder at their next step and its grants are dropped. Its session and task history stays.
          </p>
          <div className="flex items-center gap-md">
            <Button size="sm" variant="danger" disabled={disabled} onClick={() => onConfirmRemove(row.key)}>
              Remove
            </Button>
            <Button size="sm" variant="secondary" autoFocus disabled={disabled} onClick={() => onKeep(row.key)}>
              Keep
            </Button>
          </div>
        </div>
      ) : null}
      {problem || row.error ? (
        <p role="alert" className="col-start-2 m-0 px-lg text-small text-status-danger">
          {row.error ?? problem}
        </p>
      ) : null}
    </div>
  );
}
