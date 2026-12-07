// The inline form for a new entry and for editing one. A save sends the
// revision the form was opened on; when the host answers with a revision
// conflict the form fetches the newer entry and lets the user re-apply the
// edit on top of it, or take the newer text instead.

import { useState } from "react";
import { Banner, Button, Select, Textarea, TextField } from "../../../kit";
import {
  changedFields,
  draftOf,
  emptyDraft,
  formatLocalTime,
  hasDraftErrors,
  isDraftChanged,
  keywordsText,
  MEMORY_KIND_NAME,
  MEMORY_KIND_ORDER,
  type MemoryDraftVM,
  type MemoryEntryVM,
  MemoryFailure,
  type MemoryKindVM,
  memoryFailureText,
  parseKeywords,
  provenanceText,
  useMemoryCall,
  validateDraft,
} from "../../data";
import { MarkdownEditor } from "../../markdown";

export interface MemoryEditFormProps {
  readonly workspaceId: string;
  /** The entry being edited; null for a new entry. */
  readonly entry: MemoryEntryVM | null;
  readonly onSaved: (entry: MemoryEntryVM) => void;
  readonly onCancel: () => void;
}

const KIND_OPTIONS = MEMORY_KIND_ORDER.map((k) => ({ value: k, label: MEMORY_KIND_NAME[k] }));
const FIELD_NAME: Readonly<Record<keyof MemoryDraftVM, string>> = { kind: "kind", label: "label", summary: "summary", body: "body", keywords: "keywords" };

function failureOf(error: unknown): MemoryFailure {
  return error instanceof MemoryFailure ? error : new MemoryFailure("failed");
}

/** The newer version the host holds, shown next to the user's edit. */
function ConflictPanel({
  draft,
  current,
  onReapply,
  onTakeNewer,
  busy,
}: {
  readonly draft: MemoryDraftVM;
  readonly current: MemoryEntryVM;
  readonly onReapply: () => void;
  readonly onTakeNewer: () => void;
  readonly busy: boolean;
}) {
  const changed = changedFields(draft, current);
  return (
    <div
      role="alert"
      data-testid="memory-conflict"
      className="flex flex-col gap-md rounded-lg border border-border-subtle bg-tone-warning-bg p-lg text-tone-warning-fg"
    >
      <div className="flex flex-col gap-xxs">
        <p className="m-0 text-label font-medium">This entry changed while you were editing</p>
        <p className="m-0 text-small">
          {provenanceText(current.author, current.provenance)} · revision {current.revision} · {formatLocalTime(current.updatedAtMs)}.{" "}
          {changed.length > 0 ? `Your edit differs in ${changed.map((f) => FIELD_NAME[f]).join(", ")}.` : "Your edit matches it."}
        </p>
      </div>
      <div className="max-h-[140px] overflow-y-auto rounded-md bg-surface-base p-md text-small text-fg" data-testid="memory-conflict-newer">
        <p className="m-0 font-medium">{current.label}</p>
        <p className="m-0 text-fg-muted">{current.summary}</p>
        <p className="m-0 mt-xs whitespace-pre-wrap font-mono text-code-small">{current.body}</p>
      </div>
      <div className="flex flex-wrap gap-xs">
        <Button size="sm" variant="primary" busy={busy} onClick={onReapply}>
          Re-apply my edit
        </Button>
        <Button size="sm" variant="bordered" disabled={busy} onClick={onTakeNewer}>
          Use the newer version
        </Button>
      </div>
    </div>
  );
}

export function MemoryEditForm({ workspaceId, entry, onSaved, onCancel }: MemoryEditFormProps) {
  const [base, setBase] = useState<MemoryEntryVM | null>(entry);
  const [draft, setDraft] = useState<MemoryDraftVM>(() => (entry ? draftOf(entry) : emptyDraft()));
  const [keywords, setKeywords] = useState(() => keywordsText(draft.keywords));
  const [error, setError] = useState<string | null>(null);
  const [conflict, setConflict] = useState<MemoryEntryVM | null>(null);
  const save = useMemoryCall((a, args: { readonly base: MemoryEntryVM | null; readonly draft: MemoryDraftVM }) =>
    args.base ? a.update(workspaceId, args.base, args.draft) : a.add(workspaceId, args.draft),
  );
  const load = useMemoryCall((a, id: string) => a.get(workspaceId, id));

  const current: MemoryDraftVM = { ...draft, keywords: parseKeywords(keywords) };
  const errors = validateDraft(current);
  const dirty = base === null || isDraftChanged(current, base);

  const submit = async (against: MemoryEntryVM | null) => {
    setError(null);
    try {
      onSaved(await save.write({ base: against, draft: current }));
    } catch (e) {
      const failure = failureOf(e);
      if (failure.kind !== "revision_conflict" || against === null) {
        setError(memoryFailureText(failure));
        return;
      }
      try {
        setConflict(await load.write(against.id));
      } catch (loadError) {
        setError(memoryFailureText(failureOf(loadError)));
      }
    }
  };

  const reapply = () => {
    const newer = conflict;
    if (!newer) return;
    setBase(newer);
    setConflict(null);
    void submit(newer);
  };

  const takeNewer = () => {
    const newer = conflict;
    if (!newer) return;
    setBase(newer);
    setDraft(draftOf(newer));
    setKeywords(keywordsText(newer.keywords));
    setConflict(null);
  };

  const set = <K extends keyof MemoryDraftVM>(key: K, value: MemoryDraftVM[K]) => setDraft((d) => ({ ...d, [key]: value }));

  return (
    <form
      aria-label={entry ? "Edit entry" : "New entry"}
      data-part="memory-edit"
      className="flex min-h-0 min-w-0 flex-1 flex-col"
      onSubmit={(event) => {
        event.preventDefault();
        if (!hasDraftErrors(errors) && dirty && !conflict) void submit(base);
      }}
    >
      <div className="flex min-h-0 flex-1 flex-col gap-lg overflow-y-auto px-xl py-lg">
        <h3 className="m-0 text-heading font-semibold text-fg">{entry ? "Edit entry" : "New entry"}</h3>
        {conflict ? <ConflictPanel draft={current} current={conflict} busy={save.isPending} onReapply={reapply} onTakeNewer={takeNewer} /> : null}
        {error ? <Banner kind="danger" message={error} dismissible onDismiss={() => setError(null)} /> : null}
        <TextField label="Label" value={draft.label} onValueChange={(v) => set("label", v)} error={errors.label} helper="Short and unique in this workspace." />
        <Select block label="Kind" options={KIND_OPTIONS} value={draft.kind} onValueChange={(v) => v && set("kind", v as MemoryKindVM)} />
        <TextField
          label="Summary"
          value={draft.summary}
          onValueChange={(v) => set("summary", v)}
          error={errors.summary}
          helper="One line, up to 200 characters."
        />
        <div className="flex flex-col gap-xs">
          <label htmlFor="memory-body" className="text-label text-fg">
            Body (markdown)
          </label>
          <MarkdownEditor
            id="memory-body"
            aria-label="Body (markdown)"
            invalid={Boolean(errors.body)}
            minRows={8}
            value={draft.body}
            onChange={(v) => set("body", v)}
          />
          {errors.body ? <p className="m-0 text-small text-status-danger">{errors.body}</p> : null}
        </div>
        <TextField
          label="Keywords"
          value={keywords}
          onValueChange={setKeywords}
          error={errors.keywords}
          helper="Other names someone might search for, separated by commas."
        />
      </div>
      <div className="flex items-center justify-end gap-md border-t border-border-subtle px-xl py-md">
        <Button variant="secondary" size="sm" disabled={save.isPending} onClick={onCancel}>
          Cancel
        </Button>
        <Button type="submit" variant="primary" size="sm" busy={save.isPending} disabled={hasDraftErrors(errors) || !dirty || conflict !== null}>
          {entry ? "Save" : "Add entry"}
        </Button>
      </div>
    </form>
  );
}
