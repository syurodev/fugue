// The logic of the renderer's Web Worker, kept apart from the worker global
// scope so it runs under test. It owns the MessagePort to the hostlink, runs
// every call through PortClient and decodes responses (protobuf-es), so the
// main thread receives finished messages and never touches raw bytes.
import { fromBinary, type Message } from "@bufbuild/protobuf";
import { Code, ConnectError } from "@connectrpc/connect";
import { methodOf } from "../../shared/allowlist";
import { detailsOf } from "./errorDetails";
import type { MainToWorker, PortEnd, WorkerToMain } from "./messages";
import { parsePortResponse } from "./parse";
import { PortClient } from "./portClient";

/** Messages the worker may have in flight to the main thread per stream. */
const STREAM_WINDOW_MESSAGES = 32;

/** Large byte fields move to the main thread without a copy. */
export function transferablesOf(message: Message): ArrayBuffer[] {
  const out: ArrayBuffer[] = [];
  const visit = (value: unknown, depth: number): void => {
    if (value instanceof Uint8Array) {
      if (value.byteLength > 64 * 1024 && value.byteOffset === 0 && value.buffer instanceof ArrayBuffer && value.buffer.byteLength === value.byteLength)
        out.push(value.buffer);
    } else if (value && typeof value === "object" && depth < 3) {
      for (const inner of Object.values(value)) visit(inner, depth + 1);
    }
  };
  visit(message, 0);
  return out;
}

export interface WorkerHost {
  post(message: WorkerToMain, transfer?: Transferable[]): void;
}

export class RpcWorkerCore {
  private client: PortClient | null = null;
  private readonly aborts = new Map<number, AbortController>();
  private readonly windows = new Map<number, { count: number; wake: (() => void) | null }>();

  constructor(private readonly host: WorkerHost) {}

  handle(message: MainToWorker, ports: readonly PortEnd[]): void {
    switch (message.t) {
      case "port": {
        const port = ports[0];
        if (port) this.attach(port);
        return;
      }
      case "unary":
        void this.unary(message.id, message.path, message.body);
        return;
      case "stream":
        void this.stream(message.id, message.path, message.body);
        return;
      case "ack": {
        const window = this.windows.get(message.id);
        if (window) {
          window.count += message.count;
          window.wake?.();
          window.wake = null;
        }
        return;
      }
      case "cancel":
        this.aborts.get(message.id)?.abort();
        return;
    }
  }

  private attach(port: PortEnd): void {
    const previous = this.client;
    const client = new PortClient((m) => port.postMessage(m));
    this.client = client;
    previous?.closeAll();
    port.onmessage = (event) => {
      const response = parsePortResponse(event.data);
      if (response) client.handle(response);
    };
    port.addEventListener("close", () => {
      client.closeAll();
      if (this.client === client) {
        this.client = null;
        this.host.post({ t: "port-closed" });
      }
    });
    this.host.post({ t: "connected" });
  }

  private fail(id: number, err: unknown): void {
    const e = ConnectError.from(err);
    this.host.post({ t: "error", id, code: e.code, message: e.rawMessage, details: detailsOf(e) });
  }

  private methodFor(id: number, path: string, kind: "unary" | "stream") {
    const method = methodOf(path);
    const matches = method !== undefined && (kind === "unary" ? method.methodKind === "unary" : method.methodKind === "server_streaming");
    if (!matches || !this.client) {
      this.fail(
        id,
        new ConnectError(this.client ? `${path} is not available` : "not connected to the host", this.client ? Code.PermissionDenied : Code.Unavailable),
      );
      return undefined;
    }
    return method;
  }

  private async unary(id: number, path: string, body: Uint8Array): Promise<void> {
    const method = this.methodFor(id, path, "unary");
    if (!method) return;
    const ac = new AbortController();
    this.aborts.set(id, ac);
    try {
      const bytes = await (this.client as PortClient).unary(path, body, ac.signal);
      const decoded = fromBinary(method.output, bytes);
      this.host.post({ t: "unary", id, message: decoded }, transferablesOf(decoded));
    } catch (err) {
      this.fail(id, err);
    } finally {
      this.aborts.delete(id);
    }
  }

  private async stream(id: number, path: string, body: Uint8Array): Promise<void> {
    const method = this.methodFor(id, path, "stream");
    if (!method) return;
    const ac = new AbortController();
    this.aborts.set(id, ac);
    const window = { count: STREAM_WINDOW_MESSAGES, wake: null as (() => void) | null };
    this.windows.set(id, window);
    try {
      for await (const data of (this.client as PortClient).stream(path, body, ac.signal)) {
        const decoded = fromBinary(method.output, data);
        // Do not pull the next message until the main thread has room for it:
        // this is how a slow consumer reaches the HTTP/2 stream.
        while (window.count <= 0 && !ac.signal.aborted) await new Promise<void>((resolve) => (window.wake = resolve));
        if (ac.signal.aborted) break;
        window.count--;
        this.host.post({ t: "message", id, message: decoded }, transferablesOf(decoded));
      }
      if (!ac.signal.aborted) this.host.post({ t: "done", id });
    } catch (err) {
      this.fail(id, err);
    } finally {
      this.windows.delete(id);
      this.aborts.delete(id);
    }
  }
}
