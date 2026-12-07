// The diff of an import (workspace-memory §9): each item with its class and,
// for the ones that need a decision, the choices the host accepts. Apply sends
// exactly those choices. If memory changed after the preview, the host refuses
// with import_stale and the dialog offers to read the file against the new state.

import { useState } from "react";
import { Badge, Banner, Button, cn, Dialog, TextField } from "../../../kit";
import {
  buildImportChoices,
  canApplyImport,
  changedFields,
  choiceOf,
  defaultDecisions,
  draftOf,
  formatLocalTime,
  IMPORT_CHOICE_LABEL,
  IMPORT_CLASS_LABEL,
  type ImportDecisions,
  importChoicesFor,
  importSummary,
  type MemoryEntryVM,
  MemoryFailure,
  type MemoryImportClassVM,
  type MemoryImportItemVM,
  type MemoryImportPreviewVM,
  type MemoryImportResultVM,
  memoryFailureText,
  renameProblem,
  rowTitle,
  useMemoryCall,
} from "../../data";

export interface ImportSource {
  readonly name: string;
  readonly content: Uint8Array;
}

export interface ImportDialogProps {
  readonly workspaceId: string;
  readonly source: ImportSource;
  readonly preview: MemoryImportPreviewVM;
  readonly onPreview: (preview: MemoryImportPreviewVM) => void;
  readonly onClose: () => void;
  readonly onApplied: (result: MemoryImportResultVM) => void;
}

const CLASS_BADGE: Readonly<Record<MemoryImportClassVM, { variant: "status" | "neutral"; status?: "success" | "warning" | "danger" | "info" }>> = {
  add: { variant: "status", status: "success" },
  skip: { variant: "neutral" },
  conflict: { variant: "status", status: "warning" },
  label_conflict: { variant: "status", status: "warning" },
  rejected: { variant: "status", status: "danger" },
};

function Version({ title, entry, changed }: { readonly title: string; readonly entry: MemoryEntryVM | null; readonly changed: ReadonlySet<string> }) {
  if (!entry) return null;
  const mark = (field: string) => (changed.has(field) ? "bg-tone-warning-bg text-tone-warning-fg" : "text-fg-muted");
  return (
    <div className="flex min-w-0 flex-1 flex-col gap-xxs rounded-md bg-surface-base p-md" data-part="import-version" data-version={title.toLowerCase()}>
      <span className="text-caption font-medium text-fg-subtle">
        {title} · {entry.author === "user" ? "you" : "agent"} · {formatLocalTime(entry.updatedAtMs)}
      </span>
      <span className={cn("truncate rounded-xs text-label text-fg", changed.has("label") && "bg-tone-warning-bg")}>{entry.label}</span>
      <span className={cn("rounded-xs text-small", mark("summary"))}>{entry.summary}</span>
      <span className={cn("line-clamp-4 whitespace-pre-wrap rounded-xs font-mono text-code-small", mark("body"))}>{entry.body}</span>
    </div>
  );
}

function ItemRow({
  item,
  decisions,
  onChoice,
  onRename,
}: {
  readonly item: MemoryImportItemVM;
  readonly decisions: ImportDecisions;
  readonly onChoice: (choice: MemoryImportItemVM["defaultChoice"]) => void;
  readonly onRename: (label: string) => void;
}) {
  const choices = importChoicesFor(item.itemClass);
  const selected = choiceOf(decisions, item);
  const problem = renameProblem(item, decisions);
  const side = item.itemClass === "conflict" && item.local && item.imported;
  const changed = new Set<string>(side && item.local && item.imported ? changedFields(draftOf(item.imported), item.local) : []);
  const entry = item.imported ?? item.local;
  return (
    <li
      data-part="import-item"
      data-class={item.itemClass}
      data-item-id={item.itemId}
      className="flex flex-col gap-md rounded-lg border border-border-subtle bg-surface-raised p-lg"
    >
      <div className="flex min-w-0 items-center gap-md">
        <Badge {...CLASS_BADGE[item.itemClass]} className="shrink-0 px-1.5 py-0 text-caption">
          {IMPORT_CLASS_LABEL[item.itemClass]}
        </Badge>
        <span className="min-w-0 truncate text-label text-fg">{item.label || (entry ? rowTitle(entry) : item.entryId)}</span>
      </div>
      {side ? (
        <div className="flex flex-col gap-sm @[560px]:flex-row">
          <Version title="Yours" entry={item.local} changed={changed} />
          <Version title="Imported" entry={item.imported} changed={changed} />
        </div>
      ) : item.itemClass === "rejected" ? (
        <p className="m-0 text-small text-status-danger">{item.rejectReason || "This entry did not pass the checks."}</p>
      ) : item.itemClass === "label_conflict" && item.local ? (
        <p className="m-0 text-small text-fg-muted">Another entry already uses this label. Rename the imported one, or skip it.</p>
      ) : item.itemClass === "skip" ? (
        <p className="m-0 text-small text-fg-muted">Same as the entry you have, so nothing changes.</p>
      ) : (
        <p className="m-0 line-clamp-2 text-small text-fg-muted">{entry?.summary}</p>
      )}
      {choices.length > 0 ? (
        <fieldset className="m-0 flex min-w-0 flex-wrap items-center gap-xs border-0 p-0">
          <legend className="sr-only">{`Choice for ${item.label}`}</legend>
          {choices.map((choice) => (
            <Button
              key={choice}
              size="xs"
              variant={selected === choice ? "primary" : "bordered"}
              aria-pressed={selected === choice}
              onClick={() => onChoice(choice)}
            >
              {IMPORT_CHOICE_LABEL[choice]}
            </Button>
          ))}
        </fieldset>
      ) : null}
      {selected === "rename" ? (
        <TextField
          ariaLabel={`New label for ${item.label}`}
          placeholder="New label"
          value={decisions.renames[item.itemId] ?? ""}
          onValueChange={onRename}
          error={problem ?? undefined}
        />
      ) : null}
    </li>
  );
}

export function ImportDialog({ workspaceId, source, preview, onPreview, onClose, onApplied }: ImportDialogProps) {
  const [decisions, setDecisions] = useState<ImportDecisions>(() => defaultDecisions(preview));
  const [error, setError] = useState<MemoryFailure | null>(null);
  const apply = useMemoryCall((a, args: ImportDecisions) => a.applyImport(workspaceId, preview.previewId, buildImportChoices(preview, args), source.name));
  const repreview = useMemoryCall<void, MemoryImportPreviewVM>((a) => a.previewImport(workspaceId, source.content));
  const summary = importSummary(preview);
  const stale = error?.kind === "import_stale";

  const doApply = async () => {
    setError(null);
    try {
      onApplied(await apply.write(decisions));
    } catch (e) {
      setError(e instanceof MemoryFailure ? e : new MemoryFailure("failed"));
    }
  };

  const doRepreview = async () => {
    try {
      const next = await repreview.write();
      setDecisions(defaultDecisions(next));
      setError(null);
      onPreview(next);
    } catch (e) {
      setError(e instanceof MemoryFailure ? e : new MemoryFailure("failed"));
    }
  };

  const parts = (["add", "conflict", "label_conflict", "skip", "rejected"] as const)
    .filter((c) => summary[c] > 0)
    .map((c) => `${summary[c]} ${IMPORT_CLASS_LABEL[c].toLowerCase()}`);

  return (
    <Dialog
      open
      title="Import memory"
      description={`${source.name}${preview.workspaceName ? ` · exported from ${preview.workspaceName}` : ""}${preview.exportedAtMs ? ` · ${formatLocalTime(preview.exportedAtMs)}` : ""}`}
      className="w-[min(calc(100vw-2rem),860px)] @container"
      primaryLabel="Apply import"
      primaryVariant="primary"
      primaryDisabled={stale || !canApplyImport(preview, decisions)}
      busy={apply.isPending}
      onPrimary={() => void doApply()}
      onOpenChange={(open) => !open && onClose()}
    >
      <div className="flex flex-col gap-md pb-md" data-testid="memory-import-diff">
        {stale ? (
          <Banner
            kind="warning"
            title="Memory changed after this preview"
            message="Review the file against the current memory before applying."
            actionLabel="Preview again"
            onAction={() => void doRepreview()}
          />
        ) : error ? (
          <Banner kind="danger" message={memoryFailureText(error)} />
        ) : null}
        <p className="m-0 text-small text-fg-muted" data-testid="memory-import-summary">
          {parts.length > 0 ? parts.join(" · ") : "Nothing to import."}
        </p>
        <ul className="m-0 flex list-none flex-col gap-md p-0">
          {preview.items.map((item) => (
            <ItemRow
              key={item.itemId}
              item={item}
              decisions={decisions}
              onChoice={(choice) => setDecisions((d) => ({ ...d, choices: { ...d.choices, [item.itemId]: choice } }))}
              onRename={(label) => setDecisions((d) => ({ ...d, renames: { ...d.renames, [item.itemId]: label } }))}
            />
          ))}
        </ul>
      </div>
    </Dialog>
  );
}
