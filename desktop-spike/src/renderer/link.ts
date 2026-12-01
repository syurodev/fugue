// The two RpcLink implementations the renderer can use.
import type { Message } from "@bufbuild/protobuf";
import { Code, ConnectError } from "@connectrpc/connect";
import type { RpcLink } from "./transport";
import type { VmPush } from "./model";

/** Minimal async queue used by both links. */
class Queue<T> {
  private q: T[] = [];
  private waiter: { ok: (r: IteratorResult<T>) => void; err: (e: unknown) => void } | null = null;
  private end: { error?: unknown } | null = null;
  push(v: T) {
    if (this.waiter) {
      const w = this.waiter;
      this.waiter = null;
      w.ok({ value: v, done: false });
    } else this.q.push(v);
  }
  close(error?: unknown) {
    this.end = { error };
    if (this.waiter) {
      const w = this.waiter;
      this.waiter = null;
      error ? w.err(error) : w.ok({ value: undefined, done: true });
    }
  }
  next(): Promise<IteratorResult<T>> {
    if (this.q.length) return Promise.resolve({ value: this.q.shift()!, done: false });
    if (this.end) return this.end.error ? Promise.reject(this.end.error) : Promise.resolve({ value: undefined, done: true });
    return new Promise((ok, err) => (this.waiter = { ok, err }));
  }
}

// ---- variant A: ipcRenderer through the preload bridge -------------------
export interface FugueBridgeRpc {
  unary(path: string, body: Uint8Array): Promise<{ message?: unknown; error?: { code: number; message: string } }>;
  stream(id: number, path: string, body: Uint8Array): void;
  cancel(id: number): void;
  onStream(cb: (id: number, ev: { msg?: unknown; end?: boolean; error?: { code: number; message: string } }) => void): void;
}

export function createLinkA(rpc: FugueBridgeRpc): RpcLink {
  const streams = new Map<number, Queue<Message>>();
  let next = 1;
  rpc.onStream((id, ev) => {
    const q = streams.get(id);
    if (!q) return;
    if (ev.msg) q.push(ev.msg as Message);
    else if (ev.error) q.close(new ConnectError(ev.error.message, ev.error.code as Code));
    else q.close();
  });
  return {
    async unary(path, body) {
      const r = await rpc.unary(path, body);
      if (r.error) throw new ConnectError(r.error.message, r.error.code as Code);
      return r.message as Message;
    },
    stream(path, body, signal) {
      const id = next++;
      const q = new Queue<Message>();
      streams.set(id, q);
      rpc.stream(id, path, body);
      signal?.addEventListener("abort", () => rpc.cancel(id));
      return {
        [Symbol.asyncIterator]: () => ({
          next: () => q.next(),
          return: () => {
            rpc.cancel(id);
            streams.delete(id);
            return Promise.resolve({ value: undefined, done: true });
          },
        }),
      };
    },
  };
}

// ---- variant B: Web Worker that owns the MessagePort ---------------------
export interface WorkerLink extends RpcLink {
  onVm(cb: (p: VmPush) => void): void;
  setWindow(topic: string, start: number, end: number): void;
  recvLat(topic: string): Promise<number[]>;
  runS0(sizes: number[], utilityPort: MessagePort): Promise<Record<string, unknown>[]>;
}

export function createLinkB(worker: Worker): WorkerLink {
  const unary = new Map<number, { ok: (m: Message) => void; err: (e: unknown) => void }>();
  const streams = new Map<number, Queue<Message>>();
  const lat = new Map<string, (l: number[]) => void>();
  let s0: ((r: Record<string, unknown>[]) => void) | null = null;
  let vm: (p: VmPush) => void = () => {};
  let next = 1;
  worker.addEventListener("message", (ev: MessageEvent) => {
    const m = ev.data as any;
    if (m.t === "vm") vm(m);
    else if (m.t === "unary") unary.get(m.id)?.ok(m.msg), unary.delete(m.id);
    else if (m.t === "msg") streams.get(m.id)?.push(m.msg);
    else if (m.t === "done") streams.get(m.id)?.close();
    else if (m.t === "error") {
      const e = new ConnectError(m.message, m.code as Code);
      unary.get(m.id)?.err(e);
      unary.delete(m.id);
      streams.get(m.id)?.close(e);
    } else if (m.t === "recvlat") lat.get(m.topic)?.(m.lat);
    else if (m.t === "s0-sink") {
      const port = ev.ports[0]!;
      let n = 0;
      port.onmessage = () => {
        if (++n === m.count) port.postMessage(n);
      };
    } else if (m.t === "s0-done") s0?.(m.results);
  });
  return {
    onVm: (cb) => (vm = cb),
    setWindow: (topic, start, end) => worker.postMessage({ t: "window", topic, start, end }),
    recvLat: (topic) => new Promise((r) => (lat.set(topic, r), worker.postMessage({ t: "recvlat", topic }))),
    runS0: (sizes, port) => new Promise((r) => ((s0 = r), worker.postMessage({ t: "s0", sizes }, [port]))),
    unary: (path, body, signal) =>
      new Promise((ok, err) => {
        const id = next++;
        unary.set(id, { ok, err });
        signal?.addEventListener("abort", () => err(new ConnectError("aborted", Code.Canceled)));
        worker.postMessage({ t: "unary", id, path, body });
      }),
    stream(path, body, signal) {
      const id = next++;
      const q = new Queue<Message>();
      streams.set(id, q);
      worker.postMessage({ t: "stream", id, path, body });
      signal?.addEventListener("abort", () => worker.postMessage({ t: "cancel", id }));
      return {
        [Symbol.asyncIterator]: () => ({
          // Acking on pull gives the worker credit to send one more message.
          next: () => q.next().then((r) => (r.done ? r : (worker.postMessage({ t: "ack", id, n: 1 }), r))),
          return: () => {
            worker.postMessage({ t: "cancel", id });
            streams.delete(id);
            return Promise.resolve({ value: undefined, done: true });
          },
        }),
      };
    },
  };
}
