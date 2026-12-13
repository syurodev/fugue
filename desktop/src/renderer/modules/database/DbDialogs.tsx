// The two small dialogs of the Database sidebar (FUG-291): confirm a delete, and ask for the password of a connection that is
// never stored. The password is write-only: it is cleared as it is sent, and nothing keeps it.

import { useState } from "react";
import { Banner, Dialog, ServerText, TextField } from "../../../kit";
import { classifyDbError, type DbConnectionVM, dbFailureText, useDbCall } from "../../data";

export function DeleteConnectionDialog({
  conn,
  workspaceId,
  onClose,
  onDeleted,
}: {
  readonly conn: DbConnectionVM;
  readonly workspaceId: string;
  readonly onClose: () => void;
  readonly onDeleted: () => void;
}) {
  const remove = useDbCall((actions, c: DbConnectionVM) => actions.remove(c.id, workspaceId));
  const [error, setError] = useState<string | null>(null);
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      variant="confirm"
      title="Delete this connection?"
      description="The connection and its stored password are removed. The database itself is not touched."
      primaryLabel="Delete connection"
      busy={remove.isPending}
      onPrimary={() => {
        setError(null);
        remove
          .run(conn)
          .then(onDeleted)
          .catch((e: unknown) => setError(dbFailureText(classifyDbError(e))));
      }}
      onCancel={onClose}
    >
      <div className="flex flex-col gap-md">
        <p className="m-0 text-body text-fg">
          <ServerText text={conn.name} className="font-medium" />
        </p>
        {error ? <Banner kind="danger" message={error} /> : null}
      </div>
    </Dialog>
  );
}

export function ProvidePasswordDialog({
  conn,
  workspaceId,
  onClose,
}: {
  readonly conn: DbConnectionVM;
  readonly workspaceId: string;
  readonly onClose: () => void;
}) {
  const provide = useDbCall((actions, secrets: { readonly password: string }) =>
    actions.providePassword(conn.id, workspaceId, { password: secrets.password, keyPassword: "" }),
  );
  const [password, setPassword] = useState("");
  const [error, setError] = useState<string | null>(null);
  const submit = () => {
    if (password === "" || provide.isPending) return;
    const sent = password;
    // Cleared as it is sent: the host keeps it for the next attempt only, and this screen keeps nothing.
    setPassword("");
    provide
      .run({ password: sent })
      .then(onClose)
      .catch((e: unknown) => setError(dbFailureText(classifyDbError(e))));
  };
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) onClose();
      }}
      title="Enter the password"
      description="This connection does not keep its password. Fugue uses the one you enter for the next attempt only."
      primaryLabel="Use password"
      primaryDisabled={password === ""}
      busy={provide.isPending}
      onPrimary={submit}
      onCancel={onClose}
    >
      <div className="flex flex-col gap-md" data-part="db-password-prompt">
        <p className="m-0 text-body text-fg">
          <ServerText text={conn.name} className="font-medium" />
        </p>
        <TextField label="Password" variant="secret" noReveal value={password} onValueChange={setPassword} onSubmit={submit} />
        {error ? <Banner kind="danger" message={error} /> : null}
      </div>
    </Dialog>
  );
}
