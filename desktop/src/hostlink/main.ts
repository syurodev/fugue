// Entry point of the hostlink utility process. The main process forks it and
// only hands it MessagePorts; it never relays data (ES-02).
import type { MessagePortMain } from "electron";
import { HostLink } from "./link";
import { electronPort } from "./ports";
import { dialHost } from "./socket";

const link = new HostLink({
  dial: () => dialHost(),
  clientName: "fugue-desktop",
  clientVersion: process.env.FUGUE_DESKTOP_VERSION ?? "0.0.0",
});

interface ParentMessage {
  t?: unknown;
  windowId?: unknown;
}

const parent = process.parentPort;
parent.on("message", (event) => {
  const message = (event.data ?? {}) as ParentMessage;
  if (typeof message.windowId !== "number") return;
  if (message.t === "attach") {
    const port: MessagePortMain | undefined = event.ports[0];
    if (port) link.attach(message.windowId, electronPort(port));
  } else if (message.t === "detach") {
    link.detach(message.windowId);
  }
});
parent.postMessage({ t: "ready" });
