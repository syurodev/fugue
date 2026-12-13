import { KeyRound, Lock } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Badge, Banner, Button, PanelCard, SlotContainer } from "../../../kit";
import { AgentBanner } from "../../agentui";
import {
  asVaultFailure,
  useAgentUiControls,
  useAgentUiEntry,
  useStoredSecrets,
  useVaultLock,
  useVaultState,
  useWorkspaces,
  type VaultFailure,
  type VaultPhase,
} from "../../data";
import { type SlotProps, useSlotChrome } from "../../slot";
import { RecoveryKeyPanel } from "./RecoveryKeyPanel";
import { replaceRecoveryKey } from "./recoveryKey";
import { SecretStore } from "./SecretStore";
import { VaultSetupForm, VaultUnlockForm } from "./VaultGate";
import { canMutateSecrets, resolveVaultWorkspaceId, vaultFailureMessage } from "./vaultHelpers";

const PHASE_BADGE: Record<VaultPhase, { readonly label: string; readonly status: "success" | "warning" | "danger" }> = {
  unlocked: { label: "Unlocked", status: "success" },
  locked: { label: "Locked", status: "warning" },
  not_configured: { label: "Not set up", status: "warning" },
  unknown: { label: "Unknown", status: "danger" },
};

function StatusCard({ phase, onLock, locking, lockError }: { phase: VaultPhase; onLock: () => void; locking: boolean; lockError: VaultFailure | null }) {
  const badge = PHASE_BADGE[phase];
  return (
    <PanelCard>
      <div className="flex flex-wrap items-center justify-between gap-sm">
        <div className="flex min-w-[min(180px,100%)] flex-1 items-center gap-md">
          <KeyRound className="size-[var(--icon-md)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
          <div className="flex min-w-0 flex-1 flex-col">
            <span className="text-label text-fg">Host vault</span>
            <span className="text-small text-fg-muted">Secrets stay encrypted in the local host</span>
          </div>
        </div>
        <div className="flex shrink-0 flex-wrap items-center gap-sm">
          <Badge variant="status" status={badge.status}>
            {badge.label}
          </Badge>
          {phase === "unlocked" ? (
            <Button
              size="sm"
              variant="bordered"
              busy={locking}
              icon={<Lock className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
              onClick={onLock}
            >
              Lock vault
            </Button>
          ) : null}
        </div>
      </div>
      {lockError ? (
        <p role="alert" className="pt-sm text-small text-status-danger">
          {vaultFailureMessage(lockError)}
        </p>
      ) : null}
    </PanelCard>
  );
}

export function VaultSlot({ pane }: SlotProps) {
  const chrome = useSlotChrome();
  const vault = useVaultState();
  const secrets = useStoredSecrets();
  const workspaces = useWorkspaces();
  const lock = useVaultLock();
  const [recoveryKey, setRecoveryKey] = useState<Uint8Array | null>(null);
  const [lockError, setLockError] = useState<VaultFailure | null>(null);

  // The slot owns the key's bytes: they are zeroed when the slot goes away
  // before the user confirmed the key. The ref is empty during the dev-mode
  // mount/unmount probe, which happens before any key exists.
  const heldKey = useRef<Uint8Array | null>(null);
  heldKey.current = recoveryKey;
  useEffect(
    () => () => {
      heldKey.current?.fill(0);
    },
    [],
  );

  // The Secrets screen is open only (agent-ui §3.3): an agent opened it and it has no field to fill, so only the banner shows.
  const agentEntry = useAgentUiEntry("secrets.list");
  const agentControls = useAgentUiControls();
  useEffect(() => {
    if (agentEntry && !agentEntry.handled) agentControls.handled(agentEntry.request.screen, agentEntry.request.requestId);
  }, [agentEntry, agentControls]);

  const { phase } = vault.state;
  const workspaceId = resolveVaultWorkspaceId(pane.workspaceId, workspaces.data);
  const workspaceName = workspaces.data?.find((w) => w.id === workspaceId)?.name ?? "";

  const doLock = async () => {
    setLockError(null);
    try {
      await lock.mutateAsync();
    } catch (error) {
      setLockError(asVaultFailure(error));
    }
  };

  return (
    <SlotContainer chrome={chrome} layout="full">
      <div data-part="vault-slot" className="flex flex-col gap-lg">
        <AgentBanner entry={agentEntry} />
        {recoveryKey ? (
          <RecoveryKeyPanel recoveryKey={recoveryKey} onDone={() => setRecoveryKey((held) => replaceRecoveryKey(held, null))} />
        ) : (
          <>
            {vault.failed ? <Banner kind="danger" message="Could not read the vault status." actionLabel="Retry" onAction={vault.refetch} /> : null}
            {phase === "not_configured" ? <VaultSetupForm onRecoveryKey={(key) => setRecoveryKey((held) => replaceRecoveryKey(held, key))} /> : null}
            {phase === "locked" ? <VaultUnlockForm retryAfterSeconds={vault.state.retryAfterSeconds} /> : null}
            {phase === "unlocked" || phase === "unknown" ? (
              <StatusCard phase={phase} onLock={() => void doLock()} locking={lock.isPending} lockError={lockError} />
            ) : null}
            {secrets.failed ? <Banner kind="danger" message="Could not read the secret list." actionLabel="Retry" onAction={secrets.refetch} /> : null}
            <SecretStore phase={phase} secrets={secrets.secrets} workspaceId={workspaceId} workspaceName={workspaceName} mutable={canMutateSecrets(phase)} />
          </>
        )}
      </div>
    </SlotContainer>
  );
}
