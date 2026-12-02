// Root App component wired to HostConnectionManager (DA-E04) and the
// Islands App Frame (E1, DA-10): reflects connecting, connected, reconnecting,
// disconnected, and incompatible host states cleanly via Banner & TitleBar badge.
import { useEffect, useMemo, useState } from "react";
import { Banner, type ThemeMode } from "../kit";
import { createHostData, HostDataProvider } from "./data";
import { AppFrame } from "./frame/AppFrame";
import { SAMPLE_FRAME_DATA } from "./frame/sampleData";
import type { HostConnection } from "./rpc/connection";
import { HostConnectionManager, type HostConnectionState } from "./rpc/hostConnection";

function initialThemeMode(): ThemeMode {
  const param = new URLSearchParams(window.location.search).get("theme");
  if (param === "dark" || param === "light") return param;
  return window.matchMedia?.("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}

function connectionSummary(status: HostConnectionState): { label?: string; tone?: "info" | "warning" | "danger" } {
  switch (status.state) {
    case "connecting":
      return { label: "Connecting…", tone: "info" };
    case "connected":
      return {};
    case "reconnecting":
      return { label: `Reconnecting (${status.attempt})`, tone: "warning" };
    case "disconnected":
      return { label: "Disconnected", tone: "danger" };
    case "incompatible":
      return { label: "Incompatible host", tone: "danger" };
  }
}

export function App({ connection }: { connection: HostConnection }) {
  const manager = useMemo(() => new HostConnectionManager({ transport: connection.transport }), [connection.transport]);
  const hostData = useMemo(() => createHostData({ transport: connection.transport, manager }), [connection.transport, manager]);
  const [status, setStatus] = useState<HostConnectionState>(() => manager.state());

  useEffect(() => {
    const unsubscribe = manager.onStateChange(setStatus);
    manager.start();
    return () => {
      unsubscribe();
      void manager.stop();
    };
  }, [manager]);

  const badge = connectionSummary(status);

  const statusBanner =
    status.state === "connected" ? null : status.state === "connecting" ? (
      <Banner kind="info" message="Connecting to the host…" />
    ) : status.state === "reconnecting" ? (
      <Banner kind="warning" message={`Lost connection to the host (${status.reason}). Reconnecting (attempt ${status.attempt})…`} />
    ) : status.state === "disconnected" ? (
      <Banner kind="danger" message={`Not connected to the host: ${status.reason}`} actionLabel="Retry" onAction={() => manager.retry()} />
    ) : (
      <Banner kind="danger" message={`Incompatible host: ${status.reason}`} />
    );

  // The frame still shows sample content: each module swaps its slot body for
  // real host data (read through the data layer) in its own change.
  return (
    <HostDataProvider data={hostData}>
      <AppFrame
        data={SAMPLE_FRAME_DATA}
        initialTheme={initialThemeMode()}
        connectionLabel={badge.label}
        connectionStatus={badge.tone}
        statusBanner={statusBanner}
      />
    </HostDataProvider>
  );
}
