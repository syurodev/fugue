// PortClient: the worker's side of the credit protocol. It turns port
// messages into unary results and server-stream iterators. Credit for a
// message goes back to the hostlink only when the consumer pulls the next
// one, so a slow consumer stops the HTTP/2 stream instead of filling memory.
import { Code, ConnectError } from "@connectrpc/connect";
import { type Envelope, EnvelopeReader, FLAG_END_STREAM } from "../../shared/envelope";
import type { PortRequest, PortResponse, WireCode } from "../../shared/protocol";
import { connectError, detailsFromJson } from "./errorDetails";

/** Credit is returned in blocks of at least this many bytes (or when the queue empties). */
const GRANT_BLOCK_BYTES = 64 * 1024;

const codeByName: Record<WireCode, Code> = {
  canceled: Code.Canceled,
  unknown: Code.Unknown,
  invalid_argument: Code.InvalidArgument,
  deadline_exceeded: Code.DeadlineExceeded,
  not_found: Code.NotFound,
  already_exists: Code.AlreadyExists,
  permission_denied: Code.PermissionDenied,
  resource_exhausted: Code.ResourceExhausted,
  failed_precondition: Code.FailedPrecondition,
  aborted: Code.Aborted,
  out_of_range: Code.OutOfRange,
  unimplemented: Code.Unimplemented,
  internal: Code.Internal,
  unavailable: Code.Unavailable,
  data_loss: Code.DataLoss,
  unauthenticated: Code.Unauthenticated,
};

function codeOf(name: unknown): Code {
  return typeof name === "string" && name in codeByName ? codeByName[name as WireCode] : Code.Unknown;
}

/** A Connect error body: `{"code": "...", "message": "...", "details": [...]}`, or the same under `error` in an end-stream envelope. */
function errorFromJson(bytes: Uint8Array, fallback: string): ConnectError {
  try {
    const parsed = JSON.parse(new TextDecoder().decode(bytes)) as {
      code?: unknown;
      message?: unknown;
      details?: unknown;
      error?: { code?: unknown; message?: unknown; details?: unknown };
    };
    const body = parsed.error ?? parsed;
    return connectError(typeof body.message === "string" ? body.message : fallback, codeOf(body.code), detailsFromJson(body.details));
  } catch {
    return new ConnectError(fallback, Code.Unknown);
  }
}

function hasError(endStreamPayload: Uint8Array): boolean {
  try {
    const parsed = JSON.parse(new TextDecoder().decode(endStreamPayload)) as { error?: unknown };
    return parsed.error !== undefined && parsed.error !== null;
  } catch {
    return true; // an end-stream payload we cannot read is not a clean end
  }
}

function join(parts: readonly Uint8Array[]): Uint8Array {
  if (parts.length === 1) return parts[0] as Uint8Array;
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}

interface Pending {
  status: number;
  /** Body of a unary response, or of a non-200 streaming response. */
  body: Uint8Array[];
  settle(error: unknown): void;
}

export class PortClient {
  private nextId = 1;
  private readonly calls = new Map<number, Pending & { onData(buf: Uint8Array): void }>();

  constructor(private readonly send: (message: PortRequest) => void) {}

  /** Feeds one message from the hostlink. */
  handle(message: PortResponse): void {
    const call = this.calls.get(message.id);
    if (!call) return;
    switch (message.t) {
      case "head":
        call.status = message.status;
        return;
      case "data":
        call.onData(message.buf);
        return;
      case "end":
        call.settle(undefined);
        return;
      case "error":
        call.settle(new ConnectError(message.message, codeOf(message.code)));
        return;
    }
  }

  /** The port is gone: every open call fails as unavailable. */
  closeAll(): void {
    for (const call of [...this.calls.values()]) call.settle(new ConnectError("connection to the host was lost", Code.Unavailable));
  }

  unary(path: string, body: Uint8Array, signal?: AbortSignal): Promise<Uint8Array> {
    const id = this.nextId++;
    return new Promise((resolve, reject) => {
      const finish = (error: unknown) => {
        this.calls.delete(id);
        signal?.removeEventListener("abort", onAbort);
        if (error) reject(error);
        else if (call.status === 0) reject(new ConnectError("connection lost before the response", Code.Unavailable));
        else if (call.status !== 200) reject(errorFromJson(join(call.body), `http ${call.status}`));
        else resolve(call.body.length ? join(call.body) : new Uint8Array(0));
      };
      const call = {
        status: 0,
        body: [] as Uint8Array[],
        settle: finish,
        onData: (buf: Uint8Array) => {
          call.body.push(buf);
          this.send({ t: "credit", id, bytes: buf.length });
        },
      };
      const onAbort = () => {
        this.send({ t: "cancel", id });
        finish(new ConnectError("aborted", Code.Canceled));
      };
      if (signal?.aborted) return reject(new ConnectError("aborted", Code.Canceled));
      signal?.addEventListener("abort", onAbort, { once: true });
      this.calls.set(id, call);
      this.send({ t: "open", id, path, kind: "unary", body });
    });
  }

  /** The message payloads of a server stream, envelopes removed. */
  stream(path: string, body: Uint8Array, signal?: AbortSignal): AsyncIterableIterator<Uint8Array> {
    const id = this.nextId++;
    const reader = new EnvelopeReader();
    const queue: { data: Uint8Array; owed: number }[] = [];
    let waiter: { resolve(r: IteratorResult<Uint8Array>): void; reject(e: unknown): void } | null = null;
    let finished = false;
    let failure: unknown;
    let sawEnd = false;
    let partialCredited = 0; // bytes of the envelope being assembled already credited
    let returnedOwed = 0; // credit owed for the message last handed to the consumer
    let unacked = 0; // consumed bytes not yet returned as credit
    const calls = this.calls;
    const call = { status: 0, body: [] as Uint8Array[], settle: finish, onData };
    calls.set(id, call);

    function grant(bytes: number, send: (m: PortRequest) => void): void {
      if (bytes > 0) send({ t: "credit", id, bytes });
    }
    const sendNow = (m: PortRequest) => this.send(m);

    function finish(error: unknown): void {
      if (finished) return;
      finished = true;
      if (!error && call.status === 0) error = new ConnectError("connection lost before the response", Code.Unavailable);
      else if (!error && call.status !== 200) error = errorFromJson(join(call.body), `http ${call.status}`);
      else if (!error && !sawEnd) error = new ConnectError("stream ended without an end-stream envelope", Code.Unavailable);
      failure = error;
      forget();
      if (waiter) {
        const w = waiter;
        waiter = null;
        if (error) w.reject(error);
        else w.resolve({ value: undefined, done: true });
      }
    }

    function forget(): void {
      calls.delete(id);
      signal?.removeEventListener("abort", onAbort);
    }

    function onData(buf: Uint8Array): void {
      if (call.status !== 200) {
        call.body.push(buf);
        grant(buf.length, sendNow);
        return;
      }
      let envelopes: Envelope[];
      try {
        envelopes = reader.push(buf);
      } catch (err) {
        sendNow({ t: "cancel", id });
        finish(new ConnectError(err instanceof Error ? err.message : "malformed envelope", Code.DataLoss));
        return;
      }
      const before = partialCredited;
      for (const [i, envelope] of envelopes.entries()) {
        const wire = envelope.data.length + 5 - (i === 0 ? before : 0);
        if (envelope.flags & FLAG_END_STREAM) {
          sawEnd = true;
          grant(wire, sendNow);
          finish(hasError(envelope.data) ? errorFromJson(envelope.data, "stream error") : undefined);
          return;
        }
        const item = { data: envelope.data, owed: wire };
        if (waiter) {
          const w = waiter;
          waiter = null;
          returnedOwed = item.owed;
          w.resolve({ value: item.data, done: false });
        } else {
          queue.push(item);
        }
      }
      // A message larger than the credit window must still be able to arrive,
      // so the bytes of an incomplete envelope are credited as they come in.
      const pending = reader.pending;
      const fresh = envelopes.length === 0 ? pending - before : pending;
      partialCredited = pending;
      grant(fresh, sendNow);
    }

    const flush = (force: boolean) => {
      if (unacked >= GRANT_BLOCK_BYTES || (force && unacked > 0)) {
        grant(unacked, sendNow);
        unacked = 0;
      }
    };

    function onAbort(): void {
      void iterator.return?.();
    }
    signal?.addEventListener("abort", onAbort, { once: true });
    this.send({ t: "open", id, path, kind: "stream", body });

    const iterator: AsyncIterableIterator<Uint8Array> = {
      [Symbol.asyncIterator]: () => iterator,
      next: () => {
        // The previous message is done with: its credit goes back now.
        unacked += returnedOwed;
        returnedOwed = 0;
        const item = queue.shift();
        if (item) {
          returnedOwed = item.owed;
          flush(queue.length === 0);
          return Promise.resolve({ value: item.data, done: false });
        }
        flush(true);
        if (finished) {
          forget();
          return failure ? Promise.reject(failure) : Promise.resolve({ value: undefined, done: true });
        }
        return new Promise((resolve, reject) => {
          waiter = { resolve, reject };
        });
      },
      return: () => {
        if (!finished) sendNow({ t: "cancel", id });
        finished = true;
        forget();
        if (waiter) {
          const w = waiter;
          waiter = null;
          w.resolve({ value: undefined, done: true });
        }
        return Promise.resolve({ value: undefined, done: true });
      },
    };
    return iterator;
  }
}
