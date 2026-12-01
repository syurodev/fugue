import type { MessagePort as NodeMessagePort } from "node:worker_threads";
import type { MessagePortMain } from "electron";
import type { PortResponse } from "../shared/protocol";

/** What the hostlink needs from one end of a MessageChannel. */
export interface PortLike {
  post(message: PortResponse): void;
  onMessage(listener: (data: unknown) => void): void;
  onClose(listener: () => void): void;
  close(): void;
}

/**
 * Structured clone of a Uint8Array view copies its whole backing buffer, and
 * Node hands out views of pooled slabs. Send views that own their buffer.
 */
export function owned(data: Uint8Array): Uint8Array {
  return data.byteOffset === 0 && data.buffer.byteLength === data.length ? data : new Uint8Array(data);
}

function prepare(message: PortResponse): PortResponse {
  return message.t === "data" ? { ...message, buf: owned(message.buf) } : message;
}

/** The end Electron gives the utility process (MessagePortMain). */
export function electronPort(port: MessagePortMain): PortLike {
  port.start();
  return {
    post: (m) => port.postMessage(prepare(m)),
    onMessage: (cb) => port.on("message", (e) => cb(e.data)),
    onClose: (cb) => port.on("close", cb),
    close: () => port.close(),
  };
}

/** A node:worker_threads port, for tests that run the hostlink without Electron. */
export function nodePort(port: NodeMessagePort): PortLike {
  return {
    post: (m) => port.postMessage(prepare(m)),
    onMessage: (cb) => port.on("message", cb),
    onClose: (cb) => port.on("close", cb),
    close: () => port.close(),
  };
}
