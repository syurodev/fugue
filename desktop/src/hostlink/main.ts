// Entry point of the hostlink utility process. The main process forks it and
// only hands it MessagePorts and lifecycle control; it never relays host data
// through main (ES-02).
import { HostlinkAgent } from "./agent";
import { electronPort } from "./ports";

const parent = process.parentPort;

const agent = new HostlinkAgent({
  parent,
  clientName: "fugue-desktop",
  clientVersion: process.env.FUGUE_DESKTOP_VERSION ?? "0.0.0",
});

parent.on("message", (event) => {
  agent.handleMessage(
    event.data,
    event.ports.map((p) => electronPort(p)),
  );
});

parent.postMessage({ t: "ready" });
