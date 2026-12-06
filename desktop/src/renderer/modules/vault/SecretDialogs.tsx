import { useState } from "react";
import { Dialog, ShadcnTabs, ShadcnTabsList, ShadcnTabsTrigger, TextField } from "../../../kit";
import { asVaultFailure, type StoredSecretVM, useDeleteSecret, usePutSecret, type VaultFailure } from "../../data";
import { secretNameError, secretValueError, vaultFailureMessage } from "./vaultHelpers";

export interface SecretFormTarget {
  /** Set when the dialog replaces the value of an existing secret. */
  readonly existing?: StoredSecretVM;
}

interface SecretFormDialogProps extends SecretFormTarget {
  readonly workspaceId: string;
  readonly workspaceName: string;
  readonly onClose: () => void;
}

/**
 * Add a secret, or replace the value of one. Mounted only while open, so every
 * field is gone on close. The value is cleared the moment it is sent; a failure
 * asks for it again, and nothing about it is kept anywhere else.
 */
export function SecretFormDialog({ existing, workspaceId, workspaceName, onClose }: SecretFormDialogProps) {
  const put = usePutSecret();
  const [scope, setScope] = useState<"global" | "workspace">(existing?.scopeKind ?? "global");
  const [name, setName] = useState(existing?.name ?? "");
  const [description, setDescription] = useState(existing?.description ?? "");
  const [value, setValue] = useState("");
  const [failure, setFailure] = useState<VaultFailure | null>(null);
  const [touched, setTouched] = useState(false);

  const nameError = secretNameError(name);
  const valueError = secretValueError(value);
  const invalid = nameError !== null || valueError !== null || (scope === "workspace" && workspaceId === "" && !existing);

  const submit = async () => {
    setTouched(true);
    if (invalid || put.isPending) return;
    const sent = value;
    setValue("");
    setFailure(null);
    try {
      await put.mutateAsync({
        scopeKind: scope,
        scopeId: existing ? existing.scopeId : scope === "workspace" ? workspaceId : "",
        name: name.trim(),
        description,
        value: sent,
      });
      onClose();
    } catch (error) {
      setFailure(asVaultFailure(error));
    }
  };

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title={existing ? `Replace ${existing.name}` : "Add secret"}
      description={
        existing ? "The new value replaces the stored one. The old value cannot be shown." : "The value is write-only: the host never shows it again."
      }
      primaryLabel={existing ? "Replace" : "Add secret"}
      primaryVariant="primary"
      onPrimary={() => void submit()}
      onCancel={onClose}
      busy={put.isPending}
    >
      <div data-part="secret-form" className="flex flex-col gap-md pb-md">
        {existing ? null : (
          <>
            <div className="flex flex-col gap-xs">
              <span className="text-label text-fg">Scope</span>
              <ShadcnTabs className="gap-0" value={scope} onValueChange={(next) => setScope(next === "workspace" ? "workspace" : "global")}>
                <ShadcnTabsList>
                  <ShadcnTabsTrigger value="global" disabled={put.isPending}>
                    Global
                  </ShadcnTabsTrigger>
                  <ShadcnTabsTrigger value="workspace" disabled={put.isPending || workspaceId === ""}>
                    {workspaceName === "" ? "Workspace" : `Workspace · ${workspaceName}`}
                  </ShadcnTabsTrigger>
                </ShadcnTabsList>
              </ShadcnTabs>
            </div>
            <TextField
              label="Name"
              value={name}
              onValueChange={setName}
              placeholder="API_TOKEN"
              error={touched ? (nameError ?? undefined) : undefined}
              disabled={put.isPending}
            />
            <TextField label="Description (optional)" value={description} onValueChange={setDescription} disabled={put.isPending} />
          </>
        )}
        <TextField
          label="Secret value"
          variant="secret"
          noReveal
          value={value}
          onValueChange={setValue}
          onSubmit={() => void submit()}
          placeholder="Enter secret value"
          error={touched ? (valueError ?? undefined) : undefined}
          disabled={put.isPending}
        />
        {failure ? (
          <p role="alert" className="text-small text-status-danger">
            {vaultFailureMessage(failure)} Enter the value again to retry.
          </p>
        ) : null}
      </div>
    </Dialog>
  );
}

export function DeleteSecretDialog({ secret, onClose }: { readonly secret: StoredSecretVM; readonly onClose: () => void }) {
  const remove = useDeleteSecret();
  const [failure, setFailure] = useState<VaultFailure | null>(null);

  const confirm = async () => {
    if (remove.isPending) return;
    setFailure(null);
    try {
      await remove.mutateAsync(secret.secretId);
      onClose();
    } catch (error) {
      setFailure(asVaultFailure(error));
    }
  };

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      variant="confirm"
      title={`Delete ${secret.name}`}
      description="Sessions that use this secret lose access to it. This cannot be undone."
      primaryLabel="Delete secret"
      onPrimary={() => void confirm()}
      onCancel={onClose}
      busy={remove.isPending}
    >
      {failure ? (
        <p role="alert" className="pb-md text-small text-status-danger">
          {vaultFailureMessage(failure)}
        </p>
      ) : null}
    </Dialog>
  );
}
