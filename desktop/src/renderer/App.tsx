// Status page driven by HostConnectionManager (DA-E04): reflects
// connecting, connected, reconnecting (lost connection), disconnected, and
// incompatible states without polling delays.
import { useEffect, useMemo, useState } from "react";
import type { HostConnection } from "./rpc/connection";
import { HostConnectionManager, type HostConnectionState } from "./rpc/hostConnection";

export function App({ connection }: { connection: HostConnection }) {
  const manager = useMemo(() => new HostConnectionManager({ transport: connection.transport }), [connection.transport]);
  const [status, setStatus] = useState<HostConnectionState>(() => manager.state());

  useEffect(() => {
    const unsubscribe = manager.onStateChange(setStatus);
    manager.start();
    return () => {
      unsubscribe();
      void manager.stop();
    };
  }, [manager]);

  return (
    <main>
      <h1>Fugue</h1>
      {status.state === "connecting" && <p>Connecting to the host...</p>}
      {status.state === "connected" && <p>Connected to the host, version {status.hostVersion}.</p>}
      {status.state === "reconnecting" && (
        <p>
          Lost connection to the host ({status.reason}). Reconnecting (attempt {status.attempt})...
        </p>
      )}
      {status.state === "disconnected" && (
        <div>
          <p>Not connected to the host: {status.reason}</p>
          <button type="button" onClick={() => manager.retry()}>
            Retry
          </button>
        </div>
      )}
      {status.state === "incompatible" && <p>Incompatible host: {status.reason}</p>}
    </main>
  );
}
