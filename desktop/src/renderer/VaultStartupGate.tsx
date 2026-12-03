// The screen a window shows before the app frame while the vault is locked or not created yet
// (FUG-166, desktop-app row Vault). The app frame mounts only once the host says `unlocked`, so no
// session content is in the page before the unlock, and a lock while the frame is open takes the
// page back here: the frame unmounts, its layout was already saved, and it restores from the host
// on the next unlock. The forms and the recovery key panel are the Vault slot's own.

import { type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { applyThemeMode, Banner, Spinner, type ThemeMode } from "../kit";
import type { WindowControlsBridge, WindowPlatform } from "../shared/windowControls";
import { deriveWindowFailureBanners, type FailureActionKind, useVaultState } from "./data";
import { GateTitleBar } from "./frame/GateTitleBar";
import { FailureBannerStack } from "./modules/failure";
import { RecoveryKeyPanel, replaceRecoveryKey, VaultSetupForm, VaultUnlockForm } from "./modules/vault";
import type { HostConnectionState } from "./rpc/hostConnection";
import { type GateScreen, resolveGateScreen } from "./startupGate";
import { useThemePreference } from "./themePreference";

export interface VaultStartupGateProps {
  readonly children: ReactNode;
  readonly initialTheme: ThemeMode;
  readonly platformOverride?: WindowPlatform;
  readonly connectionState?: HostConnectionState;
  readonly onRetryConnection?: () => void;
}

function windowBridge(): WindowControlsBridge | undefined {
  return typeof window === "undefined" ? undefined : (window.fugue?.windowControls ?? window.windowControls);
}

function resolvePlatform(override: WindowPlatform | undefined, bridge: WindowControlsBridge | undefined): WindowPlatform {
  if (override) return override;
  if (bridge) return bridge.platform;
  return typeof navigator !== "undefined" && /Mac/i.test(navigator.platform) ? "darwin" : "linux";
}

export function VaultStartupGate({ children, initialTheme, platformOverride, connectionState, onRetryConnection }: VaultStartupGateProps) {
  const vault = useVaultState();
  const [recoveryKey, setRecoveryKey] = useState<Uint8Array | null>(null);
  const heldUnlocked = useRef(false);
  const { phase } = vault.state;
  if (!vault.isLoading && !vault.failed && phase === "unlocked") heldUnlocked.current = true;

  // The gate owns the key's bytes: they are zeroed when the window goes away before the user confirmed it.
  const heldKey = useRef<Uint8Array | null>(null);
  heldKey.current = recoveryKey;
  useEffect(
    () => () => {
      heldKey.current?.fill(0);
    },
    [],
  );

  const screen = resolveGateScreen({
    loading: vault.isLoading,
    failed: vault.failed,
    phase,
    heldUnlocked: heldUnlocked.current,
    recoveryKeyPending: recoveryKey !== null,
  });
  if (screen === "frame") return <>{children}</>;

  return (
    <GateScreenView
      screen={screen}
      initialTheme={initialTheme}
      platformOverride={platformOverride}
      connectionState={connectionState}
      onRetryConnection={onRetryConnection}
      retryAfterSeconds={vault.state.retryAfterSeconds}
      vaultReadFailed={vault.failed}
      onRetryVault={vault.refetch}
      recoveryKey={recoveryKey}
      onRecoveryKey={(key) => setRecoveryKey((held) => replaceRecoveryKey(held, key))}
    />
  );
}

interface GateScreenViewProps extends Omit<VaultStartupGateProps, "children"> {
  readonly screen: Exclude<GateScreen, "frame">;
  readonly retryAfterSeconds: number;
  readonly vaultReadFailed: boolean;
  readonly onRetryVault: () => void;
  readonly recoveryKey: Uint8Array | null;
  readonly onRecoveryKey: (key: Uint8Array | null) => void;
}

function GateScreenView({
  screen,
  initialTheme,
  platformOverride,
  connectionState,
  onRetryConnection,
  retryAfterSeconds,
  vaultReadFailed,
  onRetryVault,
  recoveryKey,
  onRecoveryKey,
}: GateScreenViewProps) {
  const bridge = windowBridge();
  const platform = resolvePlatform(platformOverride, bridge);
  useThemePreference(connectionState?.state === "connected");
  useEffect(() => {
    applyThemeMode(initialTheme);
  }, [initialTheme]);

  const connectionBanners = useMemo(() => (connectionState ? deriveWindowFailureBanners({ connection: connectionState, probes: [] }) : []), [connectionState]);
  const onBannerAction = (action: FailureActionKind) => {
    if (action === "retry") onRetryConnection?.();
  };

  let body: ReactNode;
  if (screen === "loading") {
    body = <Spinner />;
  } else if (screen === "recovery_key" && recoveryKey) {
    body = <RecoveryKeyPanel recoveryKey={recoveryKey} onDone={() => onRecoveryKey(null)} />;
  } else if (screen === "setup") {
    body = <VaultSetupForm onRecoveryKey={onRecoveryKey} />;
  } else if (screen === "unlock") {
    body = <VaultUnlockForm retryAfterSeconds={retryAfterSeconds} />;
  } else if (connectionState?.state === "connected" || connectionState === undefined) {
    // The host answers but the vault state is unreadable or not one this app knows: nothing opens.
    body = (
      <Banner
        kind="danger"
        title="Vault status unavailable"
        message={vaultReadFailed ? "Could not read the vault status." : "The vault is in a state this version of Fugue does not know."}
        actionLabel="Retry"
        onAction={onRetryVault}
      />
    );
  } else {
    body = null;
  }

  return (
    <div data-testid="vault-gate" data-screen={screen} className="flex h-screen w-screen flex-col bg-app-bg text-fg">
      <GateTitleBar platform={platform} bridge={bridge} />
      {screen === "failure" || screen === "loading" ? <FailureBannerStack banners={connectionBanners} onAction={onBannerAction} /> : null}
      <main className="flex min-h-0 flex-1 items-center justify-center overflow-auto p-lg">
        {body ? <div className="w-full max-w-[420px]">{body}</div> : null}
      </main>
    </div>
  );
}
