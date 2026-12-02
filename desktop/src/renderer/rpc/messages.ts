// Messages between the renderer's main thread and its Web Worker. The worker
// owns the hostlink MessagePort and decodes every response; the main thread
// only gets decoded messages.
import type { WireDetail } from "./errorDetails";

export type MainToWorker =
  | { t: "port" } // the MessagePort to the hostlink travels in the transfer list
  | { t: "unary"; id: number; path: string; body: Uint8Array }
  | { t: "stream"; id: number; path: string; body: Uint8Array }
  | { t: "ack"; id: number; count: number }
  | { t: "cancel"; id: number };

export type WorkerToMain =
  | { t: "connected" }
  | { t: "port-closed" }
  | { t: "unary"; id: number; message: unknown }
  | { t: "message"; id: number; message: unknown }
  | { t: "done"; id: number }
  | { t: "error"; id: number; code: number; message: string; details?: readonly WireDetail[] };

/** The part of a DOM Worker the main thread uses; node's MessagePort fits it in tests. */
export interface WorkerLike {
  postMessage(message: MainToWorker, transfer?: Transferable[]): void;
  addEventListener(type: "message", listener: (event: { data: unknown }) => void): void;
}

/** The part of a DOM or node MessagePort the worker uses. */
export interface PortEnd {
  postMessage(message: unknown): void;
  onmessage: ((event: { data: unknown }) => void) | null;
  addEventListener(type: "close", listener: () => void): void;
}
