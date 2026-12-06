import { Plus } from "lucide-react";
import { useEffect, useState } from "react";
import { Badge, Banner, Button, PanelCard } from "../../../kit";
import type { StoredSecretVM, VaultPhase } from "../../data";
import { DeleteSecretDialog, SecretFormDialog } from "./SecretDialogs";
import { formatUpdated, gateBanner, groupSecrets } from "./vaultHelpers";

interface SecretStoreProps {
  readonly phase: VaultPhase;
  readonly secrets: readonly StoredSecretVM[];
  readonly workspaceId: string;
  readonly workspaceName: string;
  readonly mutable: boolean;
}

type Dialogs = { readonly kind: "form"; readonly existing?: StoredSecretVM } | { readonly kind: "delete"; readonly secret: StoredSecretVM } | null;

/**
 * The secret metadata list (DA-E17). It is write-only: no row has a way to
 * show or copy a value, and while the vault is not unlocked every mutating
 * control is disabled but the list stays readable (INV-09).
 */
export function SecretStore({ phase, secrets, workspaceId, workspaceName, mutable }: SecretStoreProps) {
  const [dialog, setDialog] = useState<Dialogs>(null);
  const banner = gateBanner(phase);
  const groups = groupSecrets(secrets, workspaceId, workspaceName);
  const close = () => setDialog(null);

  // A vault that locks while a dialog is open (from another window, or by the
  // `vault` topic) unmounts it, and with it the plaintext in its fields.
  useEffect(() => {
    if (!mutable) setDialog(null);
  }, [mutable]);

  return (
    <div data-part="secret-store" className="flex flex-col gap-md">
      {banner ? <Banner kind="warning" message={banner} /> : null}
      <PanelCard
        title="Stored secrets"
        actions={
          <Button
            size="sm"
            variant="primary"
            disabled={!mutable}
            icon={<Plus className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
            onClick={() => setDialog({ kind: "form" })}
          >
            Add secret
          </Button>
        }
      >
        <div className="flex flex-col gap-lg">
          {groups.map((group) => (
            <section key={group.id} data-part={`secret-group-${group.id}`} aria-label={group.title} className="flex flex-col gap-xs">
              <h3 className="text-label text-fg-muted">{group.title}</h3>
              {group.secrets.length === 0 ? <p className="text-small text-fg-muted">No secrets in this scope.</p> : null}
              {group.secrets.map((secret) => (
                <div key={secret.secretId} data-part="secret-row" className="flex flex-wrap items-center justify-between gap-sm py-xs">
                  <div className="flex min-w-[min(160px,100%)] flex-1 flex-col">
                    <div className="flex flex-wrap items-center gap-sm">
                      <span className="truncate text-code-small font-mono text-fg">{secret.name}</span>
                      <Badge>{secret.scopeKind === "workspace" ? "Workspace" : "Global"}</Badge>
                    </div>
                    {secret.description ? <span className="truncate text-small text-fg-muted">{secret.description}</span> : null}
                    <span className="text-caption text-fg-muted">Updated {formatUpdated(secret.updatedAtMs)}</span>
                  </div>
                  <div className="flex shrink-0 flex-wrap items-center gap-xs">
                    <Button size="xs" variant="bordered" disabled={!mutable} onClick={() => setDialog({ kind: "form", existing: secret })}>
                      Replace
                    </Button>
                    <Button size="xs" variant="danger" disabled={!mutable} onClick={() => setDialog({ kind: "delete", secret })}>
                      Delete
                    </Button>
                  </div>
                </div>
              ))}
            </section>
          ))}
        </div>
      </PanelCard>

      {mutable && dialog?.kind === "form" ? (
        <SecretFormDialog {...(dialog.existing ? { existing: dialog.existing } : {})} workspaceId={workspaceId} workspaceName={workspaceName} onClose={close} />
      ) : null}
      {mutable && dialog?.kind === "delete" ? <DeleteSecretDialog secret={dialog.secret} onClose={close} /> : null}
    </div>
  );
}
