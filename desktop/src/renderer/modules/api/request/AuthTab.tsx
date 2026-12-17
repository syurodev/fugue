// The Auth tab (FUG-352, api-client.mdx §4.2 and §7): inherit, none, basic, bearer, API key. A credential field is a variable picker or a
// `{{variable}}` typed by hand, never a literal: the host refuses one that looks like a secret and says so when the request is saved,
// and the field tells the user before that.

import { Lock } from "lucide-react";
import { useMemo } from "react";
import { Select, type SelectOption, TextField } from "../../../../kit";
import type { ApiAuthType, ApiAuthVM } from "../../../data";
import type { VariableIndex } from "./model/variables";

const TYPES: readonly SelectOption[] = [
  { value: "inherit", label: "Inherit from the folder" },
  { value: "none", label: "No auth" },
  { value: "basic", label: "Basic" },
  { value: "bearer", label: "Bearer token" },
  { value: "api_key", label: "API key" },
];
const UNSUPPORTED_NOTE = "This auth type is not editable here yet. It is sent and saved as it is; choose another type to replace it.";

// What the host accepts in a password, token or key value (internal/apiclient/validate.go varRefExact): one or more references, each
// optionally after a scheme word such as `Bearer`. A username is not checked.
const REFERENCE_ONLY = /^(?:(?:[A-Za-z][A-Za-z0-9_-]{0,31}\s+)?\{\{\s*\$?[A-Za-z_][A-Za-z0-9_.-]{0,63}\s*\}\}\s*)+$/;

interface CredentialProps {
  readonly label: string;
  readonly value: string;
  readonly onChange: (value: string) => void;
  readonly index: VariableIndex;
  /** False for a field the host does not check, such as a username. */
  readonly checked?: boolean;
}

/** A value that is a `{{variable}}`: the field takes the text, the picker writes it. */
function CredentialField({ label, value, onChange, index, checked = true }: CredentialProps) {
  const options = useMemo<SelectOption[]>(
    () => [...index.variables].map(([name, info]) => ({ value: name, label: name, ...(info.secret ? { detail: "Secret" } : {}) })),
    [index],
  );
  const literal = checked && value.trim() !== "" && !REFERENCE_ONLY.test(value.trim());
  return (
    <div data-part="api-credential" className="flex items-start gap-sm">
      <div className="min-w-0 flex-1">
        <TextField
          label={label}
          value={value}
          placeholder="{{variable}}"
          onValueChange={onChange}
          error={literal ? "Use a variable such as {{api_token}}. The host refuses a literal value that looks like a secret." : undefined}
          helper={literal ? undefined : "A variable of the active environment, so the value stays out of the request file."}
        />
      </div>
      <div className="w-[180px] shrink-0 pt-[calc(var(--control-sm)-var(--space-xs)-2px)]">
        <Select
          aria-label={`Variable for ${label}`}
          alignItemWithTrigger={false}
          options={options}
          value={null}
          placeholder={options.length === 0 ? "No variables" : "Pick a variable"}
          disabled={options.length === 0}
          onValueChange={(name) => name && onChange(`{{${name}}}`)}
        />
      </div>
    </div>
  );
}

export interface AuthTabProps {
  readonly auth: ApiAuthVM;
  readonly onChange: (auth: ApiAuthVM) => void;
  readonly index: VariableIndex;
}

export function AuthTab({ auth, onChange, index }: AuthTabProps) {
  const set = (patch: Partial<ApiAuthVM>) => onChange({ ...auth, ...patch });
  return (
    <div data-part="api-auth" className="flex max-w-[640px] flex-col gap-lg">
      <Select
        label="Type"
        alignItemWithTrigger={false}
        options={auth.type === "unsupported" ? [{ value: "unsupported", label: `${auth.rawType} (kept as it is)` }, ...TYPES] : TYPES}
        value={auth.type}
        onValueChange={(type) => type && set({ type: type as ApiAuthType, rawType: "" })}
        block
      />
      {auth.type === "inherit" ? <p className="m-0 text-small text-fg-muted">This request uses the auth of its folder, and of the folders above it.</p> : null}
      {auth.type === "unsupported" ? (
        <p data-part="api-auth-unsupported" className="m-0 text-small text-fg-muted">
          {UNSUPPORTED_NOTE}
        </p>
      ) : null}
      {auth.type === "none" ? <p className="m-0 text-small text-fg-muted">No credentials are added to this request.</p> : null}
      {auth.type === "basic" ? (
        <>
          <CredentialField label="Username" value={auth.username} onChange={(username) => set({ username })} index={index} checked={false} />
          <CredentialField label="Password" value={auth.password} onChange={(password) => set({ password })} index={index} />
        </>
      ) : null}
      {auth.type === "bearer" ? <CredentialField label="Token" value={auth.token} onChange={(token) => set({ token })} index={index} /> : null}
      {auth.type === "api_key" ? (
        <>
          <TextField label="Key name" value={auth.apiKeyName} placeholder="X-Api-Key" onValueChange={(apiKeyName) => set({ apiKeyName })} />
          <CredentialField label="Key value" value={auth.apiKeyValue} onChange={(apiKeyValue) => set({ apiKeyValue })} index={index} />
          <Select
            label="Send in"
            alignItemWithTrigger={false}
            options={[
              { value: "header", label: "Header" },
              { value: "query", label: "Query string" },
            ]}
            value={auth.apiKeyIn}
            onValueChange={(where) => where && set({ apiKeyIn: where === "query" ? "query" : "header" })}
            block
          />
        </>
      ) : null}
      {auth.type === "basic" || auth.type === "bearer" || auth.type === "api_key" ? (
        <p className="m-0 flex items-center gap-xs text-caption text-fg-subtle">
          <Lock className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />
          The host puts the value in at send time; a secret variable is read from the vault there and never shown.
        </p>
      ) : null}
    </div>
  );
}
