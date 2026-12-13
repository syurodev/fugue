// The Schemas tab (FUG-291, database.mdx §4): which schemas the tree shows. The list is every schema the server has (ListSchemas with the
// filter ignored), so a schema the saved filter hides can be ticked again. Pattern entries of the filter (`tmp_*`) are rows of their own that can be edited or
// removed; a schema a pattern shows cannot be unticked here, the pattern has to change. Names are the server's: they render as text with
// hidden characters made visible, and each checkbox is named by its schema.

import { Plus, X } from "lucide-react";
import { Button, Checkbox, IconButton, Spinner, TextField } from "../../../kit";
import { classifyDbError, dbFailureText, useDbSchemaChoices, visibleText } from "../../data";
import { type AgentFill, agentMark } from "./agentFill";
import { useEngines } from "./engines";
import { type DbDraft, type DbDraftPatch, isFilterPattern, MAX_FILTER_ENTRIES, patternsMatching, schemaShown, toggleSchemaFilter } from "./model/databaseModel";

export interface SchemasTabProps {
  readonly draft: DbDraft;
  readonly patch: (patch: DbDraftPatch) => void;
  readonly disabled: boolean;
  /** What an agent filled in this form, for the markers (FUG-307). */
  readonly fill?: AgentFill | undefined;
}

export function SchemasTab({ draft, patch, disabled, fill }: SchemasTabProps) {
  const spec = useEngines().get(draft.engine);
  const saved = draft.id !== "";
  // The list reads the connection as it is saved: the host has no other. Typing a different database or driver in the form does not change it until Save.
  const read = useDbSchemaChoices(draft.id, draft.workspaceId, spec.treeShape === "database-schema" ? draft.database : "", saved);
  const names = (read.data ?? []).map((s) => s.name);
  const all = names.map((n) => n.name);
  const patterns = draft.schemaFilter.flatMap((entry, index) => (isFilterPattern(entry) ? [{ entry, index }] : []));
  // A name the filter holds that the server does not list and that is no pattern stays visible, so it is not dropped silently.
  const unknown = draft.schemaFilter.filter((e) => !isFilterPattern(e) && !all.includes(e));
  // By position, so the row keeps its focus while its text changes.
  const setPattern = (at: number, to: string) => patch({ schemaFilter: draft.schemaFilter.map((e, i) => (i === at ? to : e)) });
  const removeAt = (at: number) => patch({ schemaFilter: draft.schemaFilter.filter((_, i) => i !== at) });

  if (!saved) {
    return (
      <p data-part="db-schemas-note" className="m-0 text-body text-fg-muted">
        Save the connection first. The schemas are read from the server with the saved settings.
        {draft.schemaFilter.length > 0 ? (
          <span className="mt-sm block" data-part="db-schema-draft">
            The schemas to show are set to <span className="font-mono text-code-small text-fg">{visibleText(draft.schemaFilter.join(", "))}</span>.
            {agentMark(fill, "schema_filter")}
          </span>
        ) : null}
      </p>
    );
  }
  return (
    <div data-part="db-schemas" className="flex flex-col gap-md">
      <p className="m-0 text-small text-fg-muted">
        {spec.schemasHint}
        {agentMark(fill, "schema_filter")}
      </p>
      {read.isFetching && !read.data ? (
        <div className="flex items-center gap-sm text-small text-fg-muted">
          <Spinner size="sm" /> Reading the schemas…
        </div>
      ) : read.error ? (
        <p role="alert" className="m-0 text-small text-status-danger">
          {dbFailureText(classifyDbError(read.error))}
        </p>
      ) : (
        <ul data-part="db-schema-list" aria-label="Schemas to show" className="m-0 flex list-none flex-col gap-xxs p-0">
          {names.map((n) => {
            const by = patternsMatching(draft.schemaFilter, n.name, draft.database);
            return (
              <li
                key={n.name}
                className="flex items-center"
                title={by.length > 0 ? `Shown by the pattern ${by.join(", ")}. Change the pattern to hide it.` : undefined}
              >
                <Checkbox
                  label={visibleText(n.display)}
                  checked={schemaShown(draft.schemaFilter, n.name, draft.database)}
                  disabled={disabled || by.length > 0}
                  onCheckedChange={(checked) => patch({ schemaFilter: toggleSchemaFilter(draft.schemaFilter, all, n.name, checked) })}
                />
              </li>
            );
          })}
          {unknown.map((e) => (
            <li key={`u:${e}`} className="flex items-center gap-md">
              <Checkbox
                label={`${visibleText(e)} (not listed by the server)`}
                checked
                disabled={disabled}
                onCheckedChange={() => patch({ schemaFilter: draft.schemaFilter.filter((x) => x !== e) })}
              />
            </li>
          ))}
        </ul>
      )}
      <div data-part="db-schema-patterns" className="flex flex-col gap-sm">
        {patterns.map(({ entry, index }) => (
          <div key={`p${index}`} className="flex items-end gap-sm" data-part="db-schema-pattern">
            <div className="min-w-0 flex-1">
              <TextField
                label="Pattern"
                value={entry}
                onValueChange={(next) => setPattern(index, next)}
                disabled={disabled}
                helper="* stands for any run of characters."
              />
            </div>
            <IconButton
              variant="ghost"
              label={`Remove the pattern ${entry}`}
              disabled={disabled}
              icon={<X className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
              onClick={() => removeAt(index)}
            />
          </div>
        ))}
        <div>
          <Button
            size="xs"
            variant="ghost"
            disabled={disabled || draft.schemaFilter.length >= MAX_FILTER_ENTRIES}
            icon={<Plus className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
            onClick={() => patch({ schemaFilter: [...draft.schemaFilter, "*"] })}
          >
            Add a pattern
          </Button>
        </div>
      </div>
      {draft.schemaFilter.length > MAX_FILTER_ENTRIES ? (
        <p className="m-0 text-small text-status-danger">At most {MAX_FILTER_ENTRIES} entries can be chosen.</p>
      ) : null}
    </div>
  );
}
