// Delete a configuration (FUG-287, SSH-E03). The first confirmation asks the host to delete without `confirm`; a
// configuration that has users is kept and the host names the ones the user may see and counts the ones in other
// workspaces. Only then does the dialog offer to delete anyway. The count of hidden users is shown, never names.

import { useState } from "react";
import { Button, Dialog, DialogClose } from "../../../kit";
import { classifySshError, type SshConfigUserVM, type SshConfigVM, type SshDeleteVM, sshFailureText, useSshCall, visibleText } from "../../data";
import { ServerText } from "./ServerText";

export interface SshDeleteDialogProps {
  readonly config: SshConfigVM;
  readonly workspaceId: string;
  readonly onDeleted: () => void;
  readonly onClose: () => void;
}

const KIND_LABEL: Readonly<Record<string, string>> = { ssh_config: "Jumps through this configuration", database: "Database connection" };
const kindLabel = (kind: string): string => KIND_LABEL[kind] ?? "Other";

function hiddenUsersText(count: number): string {
  return count === 1 ? "1 more in another workspace" : `${count} more in other workspaces`;
}

function UserList({ users, hidden }: { readonly users: readonly SshConfigUserVM[]; readonly hidden: number }) {
  return (
    <div className="flex flex-col gap-xs pb-md">
      <h4 className="m-0 text-caption font-medium text-fg-subtle">Used by</h4>
      <ul data-part="ssh-delete-users" className="m-0 flex list-none flex-col gap-xs p-0">
        {users.map((user) => (
          <li key={`${user.kind}:${user.id}`} className="flex items-baseline gap-sm text-body text-fg">
            <ServerText text={user.name} />
            <span className="text-small text-fg-muted">{kindLabel(user.kind)}</span>
          </li>
        ))}
        {hidden > 0 ? (
          <li data-part="ssh-delete-hidden" className="text-small text-fg-muted">
            {hiddenUsersText(hidden)}
          </li>
        ) : null}
      </ul>
    </div>
  );
}

export function SshDeleteDialog({ config, workspaceId, onDeleted, onClose }: SshDeleteDialogProps) {
  const remove = useSshCall((actions, confirm: boolean) => actions.remove(config.id, workspaceId, confirm));
  const [blocked, setBlocked] = useState<SshDeleteVM | null>(null);
  const [error, setError] = useState<string | null>(null);

  const submit = async () => {
    if (remove.isPending) return;
    setError(null);
    try {
      const res = await remove.run(blocked !== null);
      if (res.deleted) onDeleted();
      else setBlocked(res);
    } catch (e) {
      setError(sshFailureText(classifySshError(e)));
    }
  };

  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      variant="confirm"
      title={`Delete ${visibleText(config.name)}`}
      description={
        blocked
          ? "Other things use this configuration. If you delete it, they can no longer connect through it."
          : "The saved settings and any stored passphrase or password are removed. This cannot be undone."
      }
      primaryLabel="Delete configuration"
      onPrimary={() => void submit()}
      onCancel={onClose}
      busy={remove.isPending}
      // The step that deletes something other things rely on is the one that should look final: the solid danger fill.
      footer={
        blocked ? (
          <>
            <DialogClose
              render={
                <Button variant="secondary" disabled={remove.isPending} onClick={onClose}>
                  Cancel
                </Button>
              }
            />
            <Button
              variant="primary"
              className="bg-status-danger text-white hover:bg-status-danger/90 active:bg-status-danger/80"
              busy={remove.isPending}
              onClick={() => void submit()}
            >
              Delete anyway
            </Button>
          </>
        ) : undefined
      }
    >
      {blocked ? <UserList users={blocked.users} hidden={blocked.hiddenUsers} /> : null}
      {error ? (
        <p role="alert" className="pb-md text-small text-status-danger">
          {error}
        </p>
      ) : null}
    </Dialog>
  );
}
