import net from "node:net";
import { MessageChannel } from "node:worker_threads";
import { HostLink, type HostLinkOptions } from "../hostlink/link";
import { nodePort } from "../hostlink/ports";
import { PortClient } from "../renderer/rpc/portClient";
import type { PortResponse } from "../shared/protocol";
import type { FakeHost } from "./fakeHost";

export function newLink(host: () => FakeHost, extra: Partial<HostLinkOptions> = {}): HostLink {
  return new HostLink({
    dial: () => Promise.resolve(net.connect(host().socketPath)),
    clientName: "test",
    clientVersion: "0",
    ...extra,
  });
}

/** One window's port pair: the hostlink gets one end, the test a PortClient on the other. */
export function openWindow(link: HostLink, windowId: number, log: PortResponse[] = []) {
  const { port1, port2 } = new MessageChannel();
  link.attach(windowId, nodePort(port1));
  const client = new PortClient((m) => port2.postMessage(m));
  port2.on("message", (m: PortResponse) => {
    log.push(m);
    client.handle(m);
  });
  let closed = false;
  port2.on("close", () => {
    closed = true;
    client.closeAll();
  });
  return {
    client,
    port: port2,
    log,
    get closed() {
      return closed;
    },
    /** Sends a raw request, bypassing PortClient. */
    raw: (m: unknown) => port2.postMessage(m),
  };
}

export const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

export async function until(cond: () => boolean, ms = 5000): Promise<void> {
  const end = Date.now() + ms;
  while (!cond()) {
    if (Date.now() > end) throw new Error("timed out waiting for a condition");
    await sleep(10);
  }
}
