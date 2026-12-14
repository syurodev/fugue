// The app frame wired to the host: its workspaces and sessions come from the
// data layer's hooks and its layout is restored from, and saved to, the host.
// This is the only place that joins the two; frame/ knows neither the hooks nor
// the RPC.

import { type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Banner, Spinner, type ThemeMode } from "../kit";
import type { WindowPlatform } from "../shared/windowControls";
import { AgentAppFrame } from "./agentui/AgentAppFrame";
import {
  classifyHostError,
  deriveWindowFailureBanners,
  type FailureActionKind,
  useFrameData,
  useVaultState,
  useVendorProbes,
  useVendorSessions,
  useWindowLayout,
} from "./data";
import type { FrameData } from "./frame/frameData";
import { decodeLayout, decodeSidebarPrefs, decodeSidebarWidth, encodeLayout } from "./frame/layoutDocument";
import type { SidebarPrefs } from "./frame/sessionListModel";
import type { CompanionSection, SlotGridState } from "./frame/types";
import { FailureBannerStack } from "./modules/failure";
import type { HostConnectionState } from "./rpc/hostConnection";
import { useThemePreference } from "./themePreference";
import { VaultStartupGate } from "./VaultStartupGate";
import { useWorkspaceDialogs } from "./workspaceDialogs";

/** The first panes of a window with no saved layout: a draft session in the main slot. */
const DEFAULT_PANES: FrameData["initialPanes"] = [{ kind: "session", title: "New session" }];

export interface HostFrameProps {
  /** The host connection is up. */
  readonly connected: boolean;
  /** The first connection attempt is still running. */
  readonly connecting: boolean;
  readonly initialTheme: ThemeMode;
  readonly platformOverride?: WindowPlatform;
  readonly connectionLabel?: string;
  readonly connectionStatus?: "info" | "success" | "warning" | "danger";
  readonly statusBanner?: ReactNode;
  /** Full connection state for deriving window-level failure banners inside HostDataProvider. */
  readonly connectionState?: HostConnectionState;
  readonly onRetryConnection?: () => void;
}

function FramePlaceholder({ banner }: { readonly banner: ReactNode }) {
  return (
    <div data-testid="frame-connecting" className="flex h-screen w-screen flex-col bg-app-bg">
      {banner}
      <div className="flex flex-1 items-center justify-center">
        <Spinner />
      </div>
    </div>
  );
}

export function HostFrame(props: HostFrameProps) {
  const { connected, connecting, statusBanner } = props;
  const everConnected = useRef(false);
  if (connected) everConnected.current = true;
  // The host's reads start once the connection is up (or has failed, so the sidebar can say so).
  if (connecting && !everConnected.current) return <FramePlaceholder banner={statusBanner} />;
  // The frame mounts only while the vault is unlocked; before that the window shows the unlock or setup screen (FUG-166).
  return (
    <VaultStartupGate
      initialTheme={props.initialTheme}
      platformOverride={props.platformOverride}
      connectionState={props.connectionState}
      onRetryConnection={props.onRetryConnection}
    >
      <LoadedFrame {...props} />
    </VaultStartupGate>
  );
}

function LoadedFrame(props: HostFrameProps) {
  const { connected, statusBanner } = props;
  const frame = useFrameData();
  const layout = useWindowLayout(true);

  // A read that failed before the connection came up is read again once it does.
  const { error, refetch } = frame;
  const wasConnected = useRef(connected);
  useEffect(() => {
    if (connected && !wasConnected.current && error) refetch();
    wasConnected.current = connected;
  }, [connected, error, refetch]);

  if (frame.isLoading || layout.status === "loading") return <FramePlaceholder banner={statusBanner} />;
  return <RestoredFrame {...props} frame={frame} layout={layout} />;
}

function RestoredFrame({
  frame,
  layout,
  initialTheme,
  platformOverride,
  connectionLabel,
  connectionStatus,
  statusBanner,
  connectionState,
  onRetryConnection,
}: HostFrameProps & { readonly frame: ReturnType<typeof useFrameData>; readonly layout: ReturnType<typeof useWindowLayout> }) {
  // Read once, when the frame first has both the layout and the session list; later changes are the user's.
  const [initialGrid] = useState(() => decodeLayout(layout.layout, frame.error ? null : new Set(frame.sessions.map((s) => s.id))) ?? undefined);
  const [initialSidebar] = useState(() => decodeSidebarPrefs(layout.layout));
  const [initialSidebarWidth] = useState(() => decodeSidebarWidth(layout.layout));
  const { save } = layout;
  // One layout document holds the grid and the sidebar's folds, so each change writes both.
  const latest = useRef<{ grid: SlotGridState | null; sidebar: SidebarPrefs; sidebarWidth: number }>({
    grid: null,
    sidebar: initialSidebar,
    sidebarWidth: initialSidebarWidth,
  });
  const saveLatest = useCallback(() => {
    if (latest.current.grid) save(encodeLayout(latest.current.grid, latest.current.sidebar, latest.current.sidebarWidth));
  }, [save]);
  const { tools, dialogs } = useWorkspaceDialogs();
  const [dismissedPinKeys, setDismissedPinKeys] = useState<ReadonlySet<string>>(() => new Set());
  const [requestedSection, setRequestedSection] = useState<{ readonly section: CompanionSection; readonly nonce: number } | undefined>(undefined);

  const probesQuery = useVendorProbes();
  const vault = useVaultState();
  const sessionsQuery = useVendorSessions();

  useThemePreference(true);

  const handleBannerAction = useCallback(
    (action: FailureActionKind) => {
      if (action === "retry") {
        onRetryConnection?.();
        void probesQuery.refetch();
        return;
      }
      if (action === "open_vault") {
        setRequestedSection((prev) => ({ section: "vault", nonce: (prev?.nonce ?? 0) + 1 }));
        return;
      }
      if (action === "open_accounts") {
        setRequestedSection((prev) => ({ section: "accounts", nonce: (prev?.nonce ?? 0) + 1 }));
      }
    },
    [onRetryConnection, probesQuery],
  );

  const handleDismissBanner = useCallback((pinKey: string) => {
    setDismissedPinKeys((prev) => new Set([...prev, pinKey]));
  }, []);

  const computedBanner = useMemo(() => {
    if (!connectionState) return statusBanner;
    if (connectionState.state === "connecting") {
      return <Banner kind="info" message="Connecting to the host…" />;
    }
    const waitingVaultSessions = (sessionsQuery.data ?? []).filter((s) => s.waitingReason === "vault_locked").length;
    const banners = deriveWindowFailureBanners({
      connection: connectionState,
      probes: probesQuery.data ?? [],
      probeError: probesQuery.error ? classifyHostError(probesQuery.error) : null,
      vaultLocked: !vault.isLoading && (vault.state.phase === "locked" || vault.failed),
      waitingVaultSessions,
      dismissedPinKeys,
    });
    if (banners.length === 0) return statusBanner;
    return <FailureBannerStack banners={banners} onAction={handleBannerAction} onDismiss={handleDismissBanner} />;
  }, [
    connectionState,
    statusBanner,
    sessionsQuery.data,
    probesQuery.data,
    probesQuery.error,
    vault.isLoading,
    vault.state.phase,
    vault.failed,
    dismissedPinKeys,
    handleBannerAction,
    handleDismissBanner,
  ]);

  const data = useMemo<FrameData>(
    () => ({
      workspaces: frame.workspaces,
      sessions: frame.sessions,
      initialPanes: DEFAULT_PANES,
      fillPanes: [],
      status: { error: frame.error ? classifyHostError(frame.error).message : undefined, onRetry: frame.refetch },
      workspaceTools: tools,
    }),
    [frame.workspaces, frame.sessions, frame.error, frame.refetch, tools],
  );
  return (
    <>
      <AgentAppFrame
        data={data}
        initialGrid={initialGrid}
        initialSidebar={initialSidebar}
        initialSidebarWidth={initialSidebarWidth}
        onSidebarWidthChange={(width) => {
          latest.current.sidebarWidth = width;
          saveLatest();
        }}
        onGridChange={(state) => {
          latest.current.grid = state;
          saveLatest();
        }}
        onSidebarChange={(prefs) => {
          latest.current.sidebar = prefs;
          saveLatest();
        }}
        initialTheme={initialTheme}
        platformOverride={platformOverride}
        connectionLabel={connectionLabel}
        connectionStatus={connectionStatus}
        statusBanner={computedBanner}
        requestedSection={requestedSection}
      />
      {dialogs}
    </>
  );
}
