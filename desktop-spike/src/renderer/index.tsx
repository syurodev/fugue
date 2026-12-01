import { createLinkA, createLinkB, type FugueBridgeRpc, type WorkerLink } from "./link";
import { mountApp } from "./app";
import { Collector } from "./metrics";
import { SCENARIOS, type Ctx } from "./scenarios";
import { createLinkTransport } from "./transport";

declare global {
  interface Window {
    fugue: {
      config: { variant: "A" | "B"; scenario: string; params: Record<string, string> };
      rpc: FugueBridgeRpc;
      requestPort(purpose: string): void;
      start(): Promise<void>;
      report(json: string): Promise<void>;
      s0: { echo(b: Uint8Array): Promise<Uint8Array>; push(size: number, count: number): Promise<void>; onChunk(cb: () => void): void };
    };
  }
}

const { variant, scenario, params } = window.fugue.config;

// The port arrives once, from the preload, as a transferred MessagePort on a
// window message from this same window. It is handed straight to the worker.
function getPort(purpose: string): Promise<MessagePort> {
  return new Promise((resolve) => {
    const on = (e: MessageEvent) => {
      if (e.source !== window || e.data?.t !== "fugue-port" || e.data.purpose !== purpose || !e.ports[0]) return;
      window.removeEventListener("message", on);
      resolve(e.ports[0]);
    };
    window.addEventListener("message", on);
    window.fugue.requestPort(purpose);
  });
}

async function main() {
  const collector = new Collector();
  const ui = mountApp(document.getElementById("root")!, collector, `variant ${variant} scenario ${scenario}`);
  await new Promise((r) => setTimeout(r, 100));
  let workerLink: WorkerLink | undefined;
  let link;
  if (variant === "B") {
    const worker = new Worker("worker.js", { type: "module" });
    workerLink = createLinkB(worker);
    const ready = new Promise<void>((r) => worker.addEventListener("message", (e) => e.data?.t === "ready" && r()));
    worker.postMessage({ t: "port" }, [await getPort("rpc")]);
    await ready;
    link = workerLink;
  } else {
    link = createLinkA(window.fugue.rpc);
  }
  const ctx: Ctx = { variant, params, transport: createLinkTransport(link), workerLink, ui, collector, fugue: window.fugue, getPort };
  let result: unknown;
  await window.fugue.start();
  try {
    result = await SCENARIOS[scenario]!(ctx);
  } catch (e) {
    result = { error: String((e as Error).stack ?? e) };
  }
  await window.fugue.report(JSON.stringify(result));
}
void main();
