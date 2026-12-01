import type { MessagePort as NodePort } from "node:worker_threads";
import type { MessagePortMain } from "electron";
import type { PortLike } from "./proxy";

/** Adapter for Electron's MessagePortMain (events carry {data}). */
export function electronPort(p: MessagePortMain): PortLike {
  p.start();
  return {
    post: (m) => p.postMessage(m),
    onMessage: (cb) => p.on("message", (e) => cb(e.data)),
    onClose: (cb) => p.on("close", cb),
    close: () => p.close(),
  };
}

/** Adapter for node:worker_threads ports (used by the Node proxy harness). */
export function nodePort(p: NodePort): PortLike {
  return {
    post: (m) => p.postMessage(m),
    onMessage: (cb) => p.on("message", cb),
    onClose: (cb) => p.on("close", cb),
    close: () => p.close(),
  };
}
