// WorkerLink: the main thread's handle on the RPC worker. It turns calls into
// worker messages and worker messages back into promises and async iterables.
import type { Message } from "@bufbuild/protobuf";
import { ConnectError } from "@connectrpc/connect";
import { connectError } from "./errorDetails";
import type { MainToWorker, WorkerLike, WorkerToMain } from "./messages";

interface Deferred {
  promise: Promise<void>;
  resolve(): void;
}

function deferred(): Deferred {
  let resolve: () => void = () => undefined;
  const promise = new Promise<void>((r) => {
    resolve = r;
  });
  return { promise, resolve };
}

class Queue<T> {
  private readonly items: T[] = [];
  private waiter: { resolve(r: IteratorResult<T>): void; reject(e: unknown): void } | null = null;
  private ended: { error?: unknown } | null = null;

  push(value: T): void {
    if (this.waiter) {
      const w = this.waiter;
      this.waiter = null;
      w.resolve({ value, done: false });
    } else {
      this.items.push(value);
    }
  }

  close(error?: unknown): void {
    this.ended = { error };
    if (!this.waiter) return;
    const w = this.waiter;
    this.waiter = null;
    if (error) w.reject(error);
    else w.resolve({ value: undefined, done: true });
  }

  next(): Promise<IteratorResult<T>> {
    const item = this.items.shift();
    if (item !== undefined) return Promise.resolve({ value: item, done: false });
    if (this.ended) return this.ended.error ? Promise.reject(this.ended.error) : Promise.resolve({ value: undefined, done: true });
    return new Promise((resolve, reject) => {
      this.waiter = { resolve, reject };
    });
  }
}

export class WorkerLink {
  private nextId = 1;
  private readonly unaries = new Map<number, { resolve(m: Message): void; reject(e: unknown): void }>();
  private readonly streams = new Map<number, Queue<Message>>();
  private connection = deferred();

  /** `onPortClosed` runs when the hostlink port died; the owner asks for a new one. */
  constructor(
    private readonly worker: WorkerLike,
    private readonly onPortClosed: () => void = () => undefined,
  ) {
    worker.addEventListener("message", (event) => this.onWorkerMessage(event.data as WorkerToMain));
  }

  /** Hands the worker its MessagePort to the hostlink. */
  attachPort(port: MessagePort): void {
    this.worker.postMessage({ t: "port" }, [port]);
  }

  /** Resolves once the worker holds a port; calls wait for it. */
  connected(): Promise<void> {
    return this.connection.promise;
  }

  async unary(path: string, body: Uint8Array, signal?: AbortSignal): Promise<Message> {
    await this.connected();
    if (signal?.aborted) throw ConnectError.from(signal.reason);
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      const onAbort = () => {
        this.worker.postMessage({ t: "cancel", id });
        this.unaries.delete(id);
        reject(ConnectError.from(signal?.reason));
      };
      signal?.addEventListener("abort", onAbort, { once: true });
      this.unaries.set(id, {
        resolve: (m) => {
          signal?.removeEventListener("abort", onAbort);
          resolve(m);
        },
        reject: (e) => {
          signal?.removeEventListener("abort", onAbort);
          reject(e);
        },
      });
      this.worker.postMessage({ t: "unary", id, path, body });
    });
  }

  stream(path: string, body: Uint8Array, signal?: AbortSignal): AsyncIterable<Message> {
    const id = this.nextId++;
    const queue = new Queue<Message>();
    const cancel = (error?: unknown) => {
      if (!this.streams.delete(id)) return;
      this.worker.postMessage({ t: "cancel", id });
      queue.close(error);
    };
    // An aborted call fails with the abort reason (canceled, or the deadline).
    signal?.addEventListener("abort", () => cancel(ConnectError.from(signal.reason)), { once: true });
    const started = this.connected().then(() => {
      if (signal?.aborted) return;
      this.streams.set(id, queue);
      this.worker.postMessage({ t: "stream", id, path, body } satisfies MainToWorker);
    });
    started.catch((e: unknown) => queue.close(e));
    return {
      [Symbol.asyncIterator]: () => ({
        // Pulling a message gives the worker room to send one more.
        next: () =>
          queue.next().then((r) => {
            if (!r.done) this.worker.postMessage({ t: "ack", id, count: 1 });
            return r;
          }),
        return: () => {
          cancel();
          return Promise.resolve({ value: undefined, done: true });
        },
      }),
    };
  }

  private onWorkerMessage(m: WorkerToMain): void {
    switch (m.t) {
      case "connected":
        this.connection.resolve();
        return;
      case "port-closed":
        this.connection = deferred();
        this.onPortClosed();
        return;
      case "unary": {
        const u = this.unaries.get(m.id);
        this.unaries.delete(m.id);
        u?.resolve(m.message as Message);
        return;
      }
      case "message":
        this.streams.get(m.id)?.push(m.message as Message);
        return;
      case "done": {
        this.streams.get(m.id)?.close();
        this.streams.delete(m.id);
        return;
      }
      case "error": {
        const err = connectError(m.message, m.code, m.details);
        const u = this.unaries.get(m.id);
        this.unaries.delete(m.id);
        u?.reject(err);
        this.streams.get(m.id)?.close(err);
        this.streams.delete(m.id);
        return;
      }
    }
  }
}
