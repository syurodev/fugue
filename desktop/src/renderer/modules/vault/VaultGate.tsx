import { KeyRound, Lock } from "lucide-react";
import { useState } from "react";
import { Button, PanelCard, TextField } from "../../../kit";
import { asVaultFailure, useVaultSetup, useVaultUnlock, type VaultFailure } from "../../data";
import { setupError, vaultFailureMessage } from "./vaultHelpers";

/** The two plaintext fields are cleared the moment the call is sent; a failure asks for them again. */
export function VaultSetupForm({ onRecoveryKey }: { readonly onRecoveryKey: (key: Uint8Array) => void }) {
  const setup = useVaultSetup();
  const [passphrase, setPassphrase] = useState("");
  const [confirm, setConfirm] = useState("");
  const [failure, setFailure] = useState<VaultFailure | null>(null);
  const [touched, setTouched] = useState(false);

  const validation = setupError(passphrase, confirm);
  const submit = async () => {
    setTouched(true);
    if (validation !== null || setup.isPending) return;
    const secret = passphrase;
    setPassphrase("");
    setConfirm("");
    setFailure(null);
    try {
      onRecoveryKey((await setup.mutateAsync(secret)).recoveryKey);
    } catch (error) {
      setFailure(asVaultFailure(error));
    }
  };

  return (
    <PanelCard title="Create your vault" description="Choose a master passphrase to protect sessions and secrets.">
      <form
        data-part="vault-setup"
        className="flex flex-col gap-md"
        onSubmit={(event) => {
          event.preventDefault();
          void submit();
        }}
      >
        <TextField
          label="Master passphrase"
          variant="secret"
          noReveal
          value={passphrase}
          onValueChange={setPassphrase}
          helper="At least 8 characters."
          disabled={setup.isPending}
        />
        <TextField
          label="Confirm passphrase"
          variant="secret"
          noReveal
          value={confirm}
          onValueChange={setConfirm}
          error={touched && validation !== null ? validation : undefined}
          disabled={setup.isPending}
        />
        {failure ? (
          <p role="alert" className="text-small text-status-danger">
            {vaultFailureMessage(failure)}
          </p>
        ) : null}
        <Button variant="primary" type="submit" busy={setup.isPending} icon={<KeyRound className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}>
          Create vault
        </Button>
        <p className="text-small text-fg-muted">You get a recovery key next. Without the passphrase or that key, the vault cannot be opened.</p>
      </form>
    </PanelCard>
  );
}

export function VaultUnlockForm({ retryAfterSeconds }: { readonly retryAfterSeconds: number }) {
  const unlock = useVaultUnlock();
  const [recovery, setRecovery] = useState(false);
  const [secret, setSecret] = useState("");
  const [failure, setFailure] = useState<VaultFailure | null>(null);

  const submit = async () => {
    if (secret === "" || unlock.isPending) return;
    const sent = secret;
    setSecret("");
    setFailure(null);
    try {
      await unlock.mutateAsync({ secret: sent, recovery });
    } catch (error) {
      setFailure(asVaultFailure(error));
    }
  };

  const switchMode = () => {
    setRecovery(!recovery);
    setSecret("");
    setFailure(null);
  };

  return (
    <PanelCard
      title={recovery ? "Use your recovery key" : "Unlock your vault"}
      description={recovery ? "Enter the recovery key you saved when you created the vault." : "Enter your passphrase to open sessions and secrets."}
    >
      <form
        data-part="vault-unlock"
        className="flex flex-col gap-md"
        onSubmit={(event) => {
          event.preventDefault();
          void submit();
        }}
      >
        <TextField
          label={recovery ? "Recovery key" : "Master passphrase"}
          variant="secret"
          noReveal
          value={secret}
          onValueChange={setSecret}
          disabled={unlock.isPending}
        />
        {failure ? (
          <p role="alert" className="text-small text-status-danger">
            {vaultFailureMessage(failure)}
          </p>
        ) : retryAfterSeconds > 0 ? (
          <p className="text-small text-fg-muted">Too many attempts. Wait {retryAfterSeconds}s before retrying.</p>
        ) : null}
        <Button
          variant="primary"
          type="submit"
          busy={unlock.isPending}
          disabled={secret === ""}
          icon={<Lock className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
        >
          {recovery ? "Unlock with recovery key" : "Unlock"}
        </Button>
        <Button variant="link" disabled={unlock.isPending} onClick={switchMode}>
          {recovery ? "Use master passphrase" : "Use recovery key"}
        </Button>
      </form>
    </PanelCard>
  );
}
