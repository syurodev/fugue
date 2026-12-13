// The Advanced tab (FUG-291): sensitive column patterns, `schema.table.column`, one per line. The host masks the matching columns
// in what it sends to an agent and in redaction (database.mdx §9); a `*` stands for any run of characters inside one part. Engines with no
// sensitive columns have no such section (see the engine spec).

import { Textarea } from "../../../kit";
import { useEngines } from "./engines";
import { type DbDraft, type DbDraftErrors, type DbDraftPatch, MAX_SENSITIVE_ENTRIES, sensitiveColumnsOf } from "./model/databaseModel";

export function AdvancedTab({
  draft,
  patch,
  errors,
  showErrors,
  disabled,
}: {
  readonly draft: DbDraft;
  readonly patch: (p: DbDraftPatch) => void;
  readonly errors: DbDraftErrors;
  readonly showErrors: boolean;
  readonly disabled: boolean;
}) {
  const spec = useEngines().get(draft.engine);
  const error = showErrors ? errors.sensitive : undefined;
  if (!spec.sensitiveColumns) {
    return (
      <p data-part="db-advanced" className="m-0 text-body text-fg-muted">
        {spec.label} has no advanced settings.
      </p>
    );
  }
  return (
    <div data-part="db-advanced" className="flex flex-col gap-xs">
      <label htmlFor="db-sensitive" className="text-label text-fg select-none">
        Sensitive columns
      </label>
      <Textarea
        id="db-sensitive"
        value={draft.sensitiveText}
        disabled={disabled}
        rows={6}
        spellCheck={false}
        placeholder={"public.users.email\npublic.*.password_hash"}
        aria-invalid={error ? true : undefined}
        aria-describedby="db-sensitive-help"
        onChange={(event) => patch({ sensitiveText: event.target.value })}
        className="min-h-[var(--control-lg)] rounded-md border-0 bg-fill-soft px-lg py-sm font-mono text-code text-fg"
      />
      <span id="db-sensitive-help" className={error ? "text-small text-status-danger" : "text-small text-fg-muted"}>
        {error ??
          `One pattern per line, schema.table.column, with * for any run of characters. ${sensitiveColumnsOf(draft.sensitiveText).length} of ${MAX_SENSITIVE_ENTRIES} used. Matching columns are masked for agents and in redaction.`}
      </span>
    </div>
  );
}
