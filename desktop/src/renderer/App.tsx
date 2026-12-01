// A status page and nothing else: whether the app is connected to the host,
// and the host's version. The screens come with the UI design.
import { createClient } from "@connectrpc/connect";
import { useEffect, useMemo, useState } from "react";
import { HostService } from "../gen/fugue/host/v1/host_pb";
import type { HostConnection } from "./rpc/connection";

const POLL_MS = 5000;

type Status = { state: "connecting" } | { state: "connected"; hostVersion: string } | { state: "unavailable"; reason: string };

export function App({ connection }: { connection: HostConnection }) {
  const client = useMemo(() => createClient(HostService, connection.transport), [connection]);
  const [status, setStatus] = useState<Status>({ state: "connecting" });

  useEffect(() => {
    let stopped = false;
    const poll = async () => {
      try {
        const res = await client.hostStatus({}, { timeoutMs: 4000 });
        if (!stopped) setStatus({ state: "connected", hostVersion: res.hostVersion });
      } catch (err) {
        if (!stopped) setStatus({ state: "unavailable", reason: err instanceof Error ? err.message : String(err) });
      }
    };
    void poll();
    const timer = setInterval(() => void poll(), POLL_MS);
    return () => {
      stopped = true;
      clearInterval(timer);
    };
  }, [client]);

  return (
    <main>
      <h1>Fugue</h1>
      {status.state === "connecting" && <p>Connecting to the host...</p>}
      {status.state === "connected" && <p>Connected to the host, version {status.hostVersion}.</p>}
      {status.state === "unavailable" && <p>Not connected to the host: {status.reason}</p>}
    </main>
  );
}
