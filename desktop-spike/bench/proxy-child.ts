// Forked Node process standing in for the proxy side: the utilityProcess
// (variant B) or the Electron main process (variant A). It talks to the
// harness over Node IPC with structured-clone ("advanced") serialization,
// which is the closest plain-Node analogue of a MessagePortMain / ipc hop.
import { monitorEventLoopDelay } from "node:perf_hooks";
import { ProxyA } from "../src/main/proxyA";
import { ProxyCore, type PortLike } from "../src/utility/proxy";

const socket = process.env.SOCKET!;
const send = (m: unknown) => void process.send!(m);

if (process.env.VARIANT === "B") {
  const core = new ProxyCore({ socketPath: socket, leadingEdge: process.env.FLUSH_MODE === "leading" });
  const port: PortLike = {
    post: (m) => send(m),
    onMessage: (cb) => process.on("message", cb),
    onClose: () => {},
    close: () => {},
  };
  core.attach(port);
} else {
  const a = new ProxyA(socket);
  const h = monitorEventLoopDelay({ resolution: 5 });
  h.enable();
  const aborts = new Map<number, AbortController>();
  process.on("message", (raw) => {
    const m = raw as { t: string; rid: number; path: string; bytes: Uint8Array };
    if (m.t === "stats") return send({ t: "stats", stats: { loopDelayP99Ms: h.percentile(99) / 1e6, loopDelayMaxMs: h.max / 1e6 } });
    if (m.t === "cancel") return aborts.get(m.rid)?.abort();
    if (m.t === "unary") {
      a.unary(m.path, m.bytes).then(
        (message) => send({ t: "unary", rid: m.rid, message }),
        (e) => send({ t: "err", rid: m.rid, message: String(e.message) }),
      );
    } else if (m.t === "stream") {
      const ac = new AbortController();
      aborts.set(m.rid, ac);
      a.stream(m.path, m.bytes, (message) => send({ t: "msg", rid: m.rid, message }), ac.signal).then(
        () => send({ t: "end", rid: m.rid }),
        (e) => send({ t: "err", rid: m.rid, message: String(e.message) }),
      );
    }
  });
}
send({ t: "ready" });
