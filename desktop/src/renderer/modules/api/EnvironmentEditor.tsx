// The environment editor (FUG-351, api-client.mdx §4.3, §6 and AC-21): the variables of one environment with their names and either a
// value or the secret they use, its origins, its label (required, no default) and the warn-before-prod-writes switch. A secret
// variable shows a lock and the secret's name; there is no field that can hold its value, and none is ever sent or shown.

import { Lock, Plus, Trash2, X } from "lucide-react";
import { useEffect, useId, useState } from "react";
import {
  Banner,
  Button,
  Checkbox,
  ComboboxField,
  cn,
  Dialog,
  IconButton,
  Select,
  ServerText,
  Switch,
  TextField,
  ToggleGroup,
  ToggleGroupItem,
} from "../../../kit";
import { type ApiEnvironmentVM, apiFailureText, useActiveEnvironment, useApiCall, useApiEnvironments } from "../../data";
import {
  type DraftErrors,
  draftFromEnvironment,
  ENV_COLORS,
  ENV_PRESETS,
  type EnvDraft,
  emptyEnvDraft,
  emptyOrigin,
  emptyVariable,
  hasErrors,
  isDirty,
  MAX_ORIGINS,
  toSaveInput,
  type VariableDraft,
  validateDraft,
  withSecret,
} from "./model/environment";
import { SecretPicker } from "./SecretPicker";
import type { ApiScope } from "./useApiScope";

const ICON = "size-[var(--icon-sm)]";
const NEW = "__new__";

interface EditorProps {
  readonly scope: ApiScope;
  readonly environment: ApiEnvironmentVM | undefined;
  readonly taken: ReadonlySet<string>;
  readonly onSaved: (name: string) => void;
  readonly onDeleted: () => void;
  readonly onUnsavedChange: (unsaved: boolean) => void;
}

function VariableRow({
  variable,
  error,
  onChange,
  onRemove,
}: {
  readonly variable: VariableDraft;
  readonly error: { readonly name?: string | undefined; readonly secretRef?: string | undefined } | undefined;
  readonly onChange: (next: VariableDraft) => void;
  readonly onRemove: () => void;
}) {
  const label = variable.name === "" ? "variable" : variable.name;
  return (
    <li data-part="api-env-variable" data-secret={variable.secret ? "true" : undefined} className="flex flex-wrap items-start gap-sm">
      <TextField
        ariaLabel={`Name of ${label}`}
        placeholder="name"
        value={variable.name}
        error={error?.name}
        onValueChange={(name) => onChange({ ...variable, name })}
        className="w-[160px] shrink-0"
      />
      {variable.secret ? (
        <SecretPicker
          ariaLabel={`Secret of ${label}`}
          secretRef={variable.secretRef}
          secretScope={variable.secretScope}
          error={error?.secretRef}
          onPick={(secretRef, secretScope) => onChange({ ...variable, secretRef, secretScope })}
        />
      ) : (
        <TextField
          ariaLabel={`Value of ${label}`}
          placeholder="value"
          value={variable.value}
          onValueChange={(value) => onChange({ ...variable, value })}
          className="min-w-[160px] flex-1"
        />
      )}
      <Checkbox label="Secret" checked={variable.secret} onCheckedChange={(secret) => onChange(withSecret(variable, secret))} />
      <IconButton
        size="sm"
        variant="ghost"
        label={`Remove ${label}`}
        onClick={onRemove}
        icon={<Trash2 className={cn(ICON, "text-icon-muted")} strokeWidth={1.5} aria-hidden />}
      />
    </li>
  );
}

function Editor({ scope, environment, taken, onSaved, onDeleted, onUnsavedChange }: EditorProps) {
  const isNew = environment === undefined;
  const [draft, setDraft] = useState<EnvDraft>(environment ? draftFromEnvironment(environment) : emptyEnvDraft());
  const [shown, setShown] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const [deleting, setDeleting] = useState(false);
  const save = useApiCall((actions, input: ReturnType<typeof toSaveInput>) => actions.saveEnvironment(scope.workspaceId, scope.rootName, input));
  const remove = useApiCall((actions, env: ApiEnvironmentVM) => actions.deleteEnvironment(scope.workspaceId, scope.rootName, env));
  const errors: DraftErrors = validateDraft(draft, isNew, taken);
  const dirty = isDirty(draft, environment);
  const formId = useId();

  // The slot asks before it leaves changes behind.
  useEffect(() => {
    onUnsavedChange(dirty);
    return () => onUnsavedChange(false);
  }, [dirty, onUnsavedChange]);

  const patch = (next: Partial<EnvDraft>) => setDraft((d) => ({ ...d, ...next }));
  const submit = () => {
    setShown(true);
    setFailure(null);
    if (hasErrors(errors) || save.isPending) return;
    save
      .run(toSaveInput(draft, environment?.version ?? ""))
      .then((saved) => {
        setShown(false);
        onSaved(saved.name);
      })
      .catch((error: unknown) => setFailure(apiFailureText(error as Parameters<typeof apiFailureText>[0])));
  };

  const labelOptions = ENV_PRESETS.map((p) => ({ value: p, label: p }));
  return (
    <form
      id={formId}
      data-part="api-env-form"
      aria-label={isNew ? "New environment" : `Environment ${environment.name}`}
      className="flex flex-col gap-xl"
      onSubmit={(event) => {
        event.preventDefault();
        submit();
      }}
    >
      {failure ? <Banner kind="danger" message={failure} /> : null}
      <section aria-label="Identity" className="flex flex-col gap-md">
        <TextField
          label="Name"
          helper={isNew ? "The file name under .fugue/api/environments/." : "The name is the file name and cannot change."}
          value={draft.name}
          disabled={!isNew}
          error={shown ? errors.name : undefined}
          onValueChange={(name) => patch({ name })}
        />
        <ComboboxField
          label="Label"
          placeholder="Choose a label"
          helper="Required. Only prod is shown red here; any label other than dev, uat or stg counts as prod-like for write warnings."
          options={labelOptions}
          value={draft.label}
          error={shown ? errors.label : undefined}
          onValueChange={(label) => patch({ label })}
        />
        <div className="flex flex-col gap-xs">
          <span id={`${formId}-color`} className="text-label text-fg">
            Color
          </span>
          <ToggleGroup
            aria-labelledby={`${formId}-color`}
            value={draft.color === "" ? [] : [draft.color]}
            onValueChange={(value: readonly string[]) => patch({ color: value[0] ?? "" })}
            variant="outline"
            size="sm"
          >
            {ENV_COLORS.map((c) => (
              <ToggleGroupItem
                key={c.hex}
                value={c.hex}
                aria-label={c.name}
                className="aria-pressed:ring-2 aria-pressed:ring-fg aria-pressed:ring-offset-1 aria-pressed:ring-offset-canvas-bg"
              >
                <span aria-hidden className={cn("size-3 rounded-full", c.swatch)} />
              </ToggleGroupItem>
            ))}
          </ToggleGroup>
        </div>
        <Switch
          label="Warn before writes in prod"
          checked={draft.warnBeforeProdWrites}
          onCheckedChange={(warnBeforeProdWrites) => patch({ warnBeforeProdWrites })}
        />
      </section>

      <section aria-label="Variables" className="flex flex-col gap-md">
        <h3 className="m-0 text-label text-fg">Variables</h3>
        {draft.variables.length === 0 ? <p className="m-0 text-small text-fg-muted">No variables. A request refers to one as {"{{name}}"}.</p> : null}
        <ul className="m-0 flex list-none flex-col gap-md p-0">
          {draft.variables.map((v) => (
            <VariableRow
              key={v.key}
              variable={v}
              error={shown ? errors.variables[v.key] : undefined}
              onChange={(next) => patch({ variables: draft.variables.map((x) => (x.key === v.key ? next : x)) })}
              onRemove={() => patch({ variables: draft.variables.filter((x) => x.key !== v.key) })}
            />
          ))}
        </ul>
        <div>
          <Button
            size="sm"
            variant="bordered"
            type="button"
            icon={<Plus className={ICON} strokeWidth={1.5} aria-hidden />}
            onClick={() => patch({ variables: [...draft.variables, emptyVariable()] })}
          >
            Add variable
          </Button>
        </div>
      </section>

      <section aria-label="Origins" className="flex flex-col gap-md">
        <h3 className="m-0 text-label text-fg">Origins</h3>
        <p className="m-0 text-small text-fg-muted">The origins an agent may send to in this environment. You see and edit them here.</p>
        <ul className="m-0 flex list-none flex-col gap-sm p-0">
          {draft.origins.map((o, i) => (
            <li key={o.key} className="flex items-start gap-sm">
              <TextField
                ariaLabel={`Origin ${i + 1}`}
                placeholder="https://api.example.internal"
                value={o.text}
                error={shown ? errors.origins[o.key] : undefined}
                onValueChange={(text) => patch({ origins: draft.origins.map((x) => (x.key === o.key ? { ...x, text } : x)) })}
                className="min-w-0 flex-1"
              />
              <IconButton
                size="sm"
                variant="ghost"
                label={`Remove origin ${i + 1}`}
                onClick={() => patch({ origins: draft.origins.filter((x) => x.key !== o.key) })}
                icon={<X className={cn(ICON, "text-icon-muted")} strokeWidth={1.5} aria-hidden />}
              />
            </li>
          ))}
        </ul>
        <div>
          <Button
            size="sm"
            variant="bordered"
            type="button"
            disabled={draft.origins.length >= MAX_ORIGINS}
            icon={<Plus className={ICON} strokeWidth={1.5} aria-hidden />}
            onClick={() => patch({ origins: [...draft.origins, emptyOrigin()] })}
          >
            Add origin
          </Button>
        </div>
      </section>

      <div className="flex flex-wrap items-center justify-between gap-sm border-t border-border-subtle pt-lg">
        <div>
          {environment ? (
            <Button size="sm" variant="ghost" type="button" icon={<Trash2 className={ICON} strokeWidth={1.5} aria-hidden />} onClick={() => setDeleting(true)}>
              Delete environment
            </Button>
          ) : null}
        </div>
        <Button size="sm" variant="primary" type="submit" busy={save.isPending} disabled={!dirty && !isNew}>
          Save environment
        </Button>
      </div>
      {deleting && environment ? (
        <DeleteEnvironmentDialog
          environment={environment}
          busy={remove.isPending}
          onConfirm={() =>
            remove
              .run(environment)
              .then(() => {
                setDeleting(false);
                onDeleted();
              })
              .catch((error: unknown) => {
                setDeleting(false);
                setFailure(apiFailureText(error as Parameters<typeof apiFailureText>[0]));
              })
          }
          onClose={() => setDeleting(false)}
        />
      ) : null}
    </form>
  );
}

function DeleteEnvironmentDialog({
  environment,
  busy,
  onConfirm,
  onClose,
}: {
  readonly environment: ApiEnvironmentVM;
  readonly busy: boolean;
  readonly onConfirm: () => void;
  readonly onClose: () => void;
}) {
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      variant="confirm"
      title="Delete this environment?"
      description="Its file is removed. The secrets it points at stay in the vault."
      primaryLabel="Delete environment"
      busy={busy}
      onPrimary={onConfirm}
      onCancel={onClose}
    >
      <p className="m-0 text-body text-fg">
        <ServerText text={environment.name} className="font-medium" />
      </p>
    </Dialog>
  );
}

/** The summary line of an environment in the picker: its label and, for secrets, how many names are bound (never the values). */
function summaryOf(env: ApiEnvironmentVM): string {
  const secrets = env.variables.filter((v) => v.secret).length;
  return secrets === 0 ? env.label : `${env.label} · ${secrets} secret${secrets === 1 ? "" : "s"}`;
}

export function EnvironmentEditor({ scope, onUnsavedChange }: { readonly scope: ApiScope; readonly onUnsavedChange: (unsaved: boolean) => void }) {
  const list = useApiEnvironments(scope.workspaceId, scope.rootName);
  const environments = list.data?.environments ?? [];
  const [choice, setChoice] = useState<string | null>(null);
  const active = useActiveEnvironment(scope.workspaceId).data ?? "";
  // The editor opens on the environment the bar has chosen, else the first one.
  const picked = choice ?? (environments.some((e) => e.name === active) ? active : (environments[0]?.name ?? NEW));
  const environment = picked === NEW ? undefined : environments.find((e) => e.name === picked);
  const taken = new Set(environments.map((e) => e.name.toLowerCase()));
  const options = [...environments.map((e) => ({ value: e.name, label: e.name, detail: summaryOf(e) })), { value: NEW, label: "New environment" }];

  return (
    <div data-part="api-env-editor" data-testid="api-env-editor" className="flex min-w-0 flex-col gap-xl">
      <div className="flex flex-wrap items-end gap-md">
        <div className="min-w-[200px] flex-1">
          <Select
            label="Environment"
            block
            alignItemWithTrigger={false}
            options={options}
            value={environment ? environment.name : NEW}
            onValueChange={(next) => next !== null && setChoice(next)}
          />
        </div>
        {environments.length > 0 && picked !== NEW ? (
          <Button size="sm" variant="bordered" icon={<Plus className={ICON} strokeWidth={1.5} aria-hidden />} onClick={() => setChoice(NEW)}>
            New environment
          </Button>
        ) : null}
      </div>
      {list.error ? <Banner kind="danger" message={apiFailureText(list.error)} actionLabel="Retry" onAction={list.refetch} /> : null}
      <Editor
        key={environment ? `${environment.name}:${environment.version}` : NEW}
        scope={scope}
        environment={environment}
        taken={taken}
        onSaved={(name) => setChoice(name)}
        onDeleted={() => setChoice(null)}
        onUnsavedChange={onUnsavedChange}
      />
      <p className="m-0 flex items-center gap-xs text-caption text-fg-subtle">
        <Lock className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />A secret variable stores only the name of the secret. Its value is read from the
        vault when a request is sent.
      </p>
    </div>
  );
}
