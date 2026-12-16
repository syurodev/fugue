// The picker of the secret a variable uses (FUG-351, AC-21): the names of the secrets in the store, never a value. A locked vault
// lists no names, so a name already chosen stays selectable and the picker says why the list is short. Picking a secret also sets
// the scope it lives in, since the host opens it by name and scope.

import { Lock } from "lucide-react";
import { useMemo } from "react";
import { Select, type SelectOption } from "../../../kit";
import { useStoredSecrets } from "../../data";
import type { SecretScope } from "./model/environment";

export interface SecretPickerProps {
  readonly secretRef: string;
  readonly secretScope: SecretScope;
  readonly onPick: (secretRef: string, secretScope: SecretScope) => void;
  readonly error?: string | undefined;
  readonly ariaLabel: string;
}

const encode = (name: string, scope: SecretScope) => `${scope}:${name}`;

export function SecretPicker({ secretRef, secretScope, onPick, error, ariaLabel }: SecretPickerProps) {
  const stored = useStoredSecrets();
  const options = useMemo<readonly SelectOption[]>(() => {
    const listed = stored.secrets.map((s) => ({
      value: encode(s.name, s.scopeKind),
      label: s.name,
      detail: s.scopeKind === "workspace" ? "Workspace" : "Global",
    }));
    const chosen = encode(secretRef, secretScope);
    // A secret that is chosen but not listed (a locked vault, a deleted secret) stays visible so the row never looks empty.
    return secretRef !== "" && !listed.some((o) => o.value === chosen)
      ? [{ value: chosen, label: secretRef, detail: secretScope === "workspace" ? "Workspace" : "Global" }, ...listed]
      : listed;
  }, [stored.secrets, secretRef, secretScope]);

  return (
    <div data-part="api-secret-picker" className="flex min-w-0 flex-1 items-center gap-sm">
      <Lock className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
      <Select
        aria-label={ariaLabel}
        block
        alignItemWithTrigger={false}
        options={options}
        value={secretRef === "" ? null : encode(secretRef, secretScope)}
        placeholder={stored.failed ? "Secrets are not available" : "Pick a secret"}
        error={error}
        onValueChange={(value) => {
          const picked = options.find((o) => o.value === value);
          if (picked) onPick(picked.label, picked.value.startsWith("workspace:") ? "workspace" : "global");
        }}
        className="min-w-0 flex-1"
      />
    </div>
  );
}
