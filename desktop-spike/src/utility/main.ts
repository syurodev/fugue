import type {} from "electron";
import type { MessagePortMain } from "electron";
// utilityProcess entry (variant B). The main process only hands over ports.
import { ProxyCore } from "./proxy";
import { electronPort } from "./ports";

const socketPath = process.env.FUGUE_SPIKE_SOCKET;
if (!socketPath) throw new Error("FUGUE_SPIKE_SOCKET missing");
// Bench only: S0 sends buffers of a given size to measure raw port throughput.
function serveS0(p: MessagePortMain): void {
  p.start();
  p.on("message", (ev) => {
    const { size, count, transfer } = ev.data as { size: number; count: number; transfer: boolean };
    for (let i = 0; i < count; i++) {
      const buf = new Uint8Array(size);
      try {
        // MessagePortMain only transfers ports; this records whether an
        // ArrayBuffer transfer is accepted at all.
        (p.postMessage as (m: unknown, t?: unknown[]) => void)({ t: "chunk", buf }, transfer ? [buf.buffer] : []);
      } catch (err) {
        p.postMessage({ t: "unsupported", error: String((err as Error).message) });
        return;
      }
    }
  });
}

const core = new ProxyCore({ socketPath, leadingEdge: process.env.FLUSH_MODE === "leading" });
const parent = process.parentPort;
parent.on("message", (e) => {
  const d = e.data as { t?: string } | null;
  if (d?.t === "attach" && e.ports[0]) core.attach(electronPort(e.ports[0]));
  else if (d?.t === "attach-s0" && e.ports[0] && process.env.FUGUE_SPIKE_BENCH === "1") serveS0(e.ports[0]);
  else if (d?.t === "stats") parent.postMessage({ t: "stats", stats: core.stats(), rss: process.memoryUsage().rss });
});
parent.postMessage({ t: "ready" });
