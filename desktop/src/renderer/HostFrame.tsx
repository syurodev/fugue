// The app frame wired to the host: its workspaces and sessions come from the
// data layer's hooks and its layout is restored from, and saved to, the host.
// This is the only place that joins the two; frame/ knows neither the hooks nor
// the RPC.

import { type ReactNode, useEffect, useMemo, useRef, useState } from "react";
import { Spinner, type ThemeMode } from "../kit";
import type { WindowPlatform } from "../shared/windowControls";
import { useFrameData, useWindowLayout } from "./data";
import { AppFrame } from "./frame/AppFrame";
import type { FrameData } from "./frame/frameData";
import { decodeLayout, encodeLayout } from "./frame/layoutDocument";
import { useThemePreference } from "./themePreference";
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
  return <LoadedFrame {...props} />;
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
}: HostFrameProps & { readonly frame: ReturnType<typeof useFrameData>; readonly layout: ReturnType<typeof useWindowLayout> }) {
  // Read once, when the frame first has both the layout and the session list; later changes are the user's.
  const [initialGrid] = useState(() => decodeLayout(layout.layout, frame.error ? null : new Set(frame.sessions.map((s) => s.id))) ?? undefined);
  const { save } = layout;
  const { tools, dialogs } = useWorkspaceDialogs();
  useThemePreference(true);
  const data = useMemo<FrameData>(
    () => ({
      workspaces: frame.workspaces,
      sessions: frame.sessions,
      initialPanes: DEFAULT_PANES,
      fillPanes: [],
      status: { error: frame.error?.message, onRetry: frame.refetch },
      workspaceTools: tools,
    }),
    [frame.workspaces, frame.sessions, frame.error, frame.refetch, tools],
  );
  return (
    <>
      <AppFrame
        data={data}
        initialGrid={initialGrid}
        onGridChange={(state) => save(encodeLayout(state))}
        initialTheme={initialTheme}
        platformOverride={platformOverride}
        connectionLabel={connectionLabel}
        connectionStatus={connectionStatus}
        statusBanner={statusBanner}
      />
      {dialogs}
    </>
  );
}
