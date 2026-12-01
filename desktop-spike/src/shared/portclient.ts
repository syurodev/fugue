// Client half of the credit protocol. Runs inside the renderer Web Worker and
// in the Node proxy harness (same code in both). Credit is granted only when
// the consumer pulls a message, so a slow consumer stops the HTTP/2 stream.
import { Code, ConnectError } from "@connectrpc/connect";
import { EnvelopeReader, FLAG_END_STREAM } from "./envelope";
import type { PortReq, PortRes } from "./protocol";

const GRANT_BATCH = 64 * 1024;

function codeOf(name: string): Code {
  const pascal = name.split("_").map((p) => p.charAt(0).toUpperCase() + p.slice(1)).join("");
  const c = (Code as unknown as Record<string, number | string>)[pascal];
  return typeof c === "number" ? c : Code.Unknown;
}

function concat(parts: Uint8Array[]): Uint8Array {
  if (parts.length === 1) return parts[0]!;
  let n = 0;
  for (const p of parts) n += p.length;
  const out = new Uint8Array(n);
  let o = 0;
  for (const p of parts) {
    out.set(p, o);
    o += p.length;
  }
  return out;
}

function connectErrorFromJson(bytes: Uint8Array, fallback: string): ConnectError {
  try {
    const j = JSON.parse(new TextDecoder().decode(bytes)) as { code?: string; message?: string; error?: { code?: string; message?: string } };
    const e = j.error ?? j;
    return new ConnectError(e.message ?? fallback, codeOf(e.code ?? "unknown"));
  } catch {
    return new ConnectError(fallback, Code.Unknown);
  }
}

interface Call {
  status: number;
  stream: boolean;
  reader: EnvelopeReader;
  chunks: Uint8Array[]; // unary body or non-200 stream body
  q: { data: Uint8Array; wire: number }[];
  waiter: ((v: IteratorResult<{ data: Uint8Array; wire: number }>) => void) | null;
  rejecter: ((e: unknown) => void) | null;
  done: boolean;
  error: unknown;
  unaryResolve?: (b: Uint8Array) => void;
  unaryReject?: (e: unknown) => void;
  unacked: number;
  sawEndEnvelope: boolean;
  partialGranted: number; // credit already granted for the in-progress envelope
}

export class PortClient {
  private nextId = 1;
  private calls = new Map<number, Call>();
  constructor(private send: (m: PortReq) => void) {}

  handle(m: PortRes): void {
    if (m.t === "stats") return;
    const c = this.calls.get(m.id);
    if (!c) return;
    if (m.t === "head") c.status = m.status;
    else if (m.t === "err") this.finish(m.id, c, new ConnectError(m.message, codeOf(m.code)));
    else if (m.t === "end") this.finish(m.id, c, undefined);
    else if (m.t === "data") this.onData(m.id, c, m.buf);
  }

  private onData(id: number, c: Call, buf: Uint8Array): void {
    if (!c.stream || c.status !== 200) {
      c.chunks.push(buf);
      this.send({ t: "credit", id, bytes: buf.length });
      return;
    }
    try {
      const before = c.partialGranted;
      const envs = c.reader.push(buf);
      for (const [i, e] of envs.entries()) {
        if (e.flags & FLAG_END_STREAM) {
          c.sawEndEnvelope = true;
          const err = connectErrorFromJson(e.data, "stream error");
          const json = new TextDecoder().decode(e.data);
          this.finish(id, c, json.includes('"error"') ? err : undefined);
          this.send({ t: "credit", id, bytes: e.data.length + 5 - (i === 0 ? before : 0) });
          return;
        }
        // Part of this envelope may already be credited (see below).
        this.push(c, { data: e.data, wire: e.data.length + 5 - (i === 0 ? before : 0) });
      }
      // An envelope larger than the credit window must still be able to
      // arrive, so bytes of an incomplete envelope are credited on arrival.
      const carry = c.reader.pending;
      const fresh = envs.length === 0 ? carry - before : carry;
      c.partialGranted = carry;
      if (fresh > 0) this.send({ t: "credit", id, bytes: fresh });
    } catch (err) {
      this.finish(id, c, err);
    }
  }

  private push(c: Call, item: { data: Uint8Array; wire: number }): void {
    if (c.waiter) {
      const w = c.waiter;
      c.waiter = c.rejecter = null;
      w({ value: item, done: false });
    } else c.q.push(item);
  }

  private finish(id: number, c: Call, error: unknown): void {
    if (c.done) return;
    c.done = true;
    if (!c.stream) {
      if (error) c.unaryReject?.(error);
      else if (c.status !== 200) c.unaryReject?.(connectErrorFromJson(concat(c.chunks), `http ${c.status}`));
      else c.unaryResolve?.(c.chunks.length ? concat(c.chunks) : new Uint8Array(0));
      this.calls.delete(id);
      return;
    }
    if (!error && c.status !== 200) error = connectErrorFromJson(concat(c.chunks), `http ${c.status}`);
    // A Connect stream always ends with an end-stream envelope; an EOF
    // without one means the connection died (host killed), never a clean end.
    else if (!error && !c.sawEndEnvelope) error = new ConnectError("stream ended without end-stream envelope", Code.Unavailable);
    c.error = error;
    if (c.waiter) {
      const w = c.waiter;
      const r = c.rejecter;
      c.waiter = c.rejecter = null;
      if (error) r?.(error);
      else w({ value: undefined, done: true });
    }
  }

  private newCall(stream: boolean): [number, Call] {
    const id = this.nextId++;
    const c: Call = { status: 0, stream, reader: new EnvelopeReader(), chunks: [], q: [], waiter: null, rejecter: null, done: false, error: undefined, unacked: 0, sawEndEnvelope: false, partialGranted: 0 };
    this.calls.set(id, c);
    return [id, c];
  }

  unary(path: string, body: Uint8Array, signal?: AbortSignal): Promise<Uint8Array> {
    const [id, c] = this.newCall(false);
    return new Promise((resolve, reject) => {
      c.unaryResolve = resolve;
      c.unaryReject = reject;
      signal?.addEventListener("abort", () => {
        this.send({ t: "cancel", id });
        this.finish(id, c, new ConnectError("aborted", Code.Canceled));
      });
      this.send({ t: "open", id, path, stream: false, body });
    });
  }

  /** Yields {data, wire}. Credit for a message is granted when the NEXT one is
   * requested, i.e. after the consumer finished with it. */
  stream(path: string, body: Uint8Array, signal?: AbortSignal): AsyncIterableIterator<{ data: Uint8Array; wire: number }> {
    const [id, c] = this.newCall(true);
    this.send({ t: "open", id, path, stream: true, body });
    signal?.addEventListener("abort", () => it.return!());
    let prevWire = 0;
    const grant = (force: boolean) => {
      if (c.unacked >= GRANT_BATCH || (force && c.unacked > 0)) {
        this.send({ t: "credit", id, bytes: c.unacked });
        c.unacked = 0;
      }
    };
    const it: AsyncIterableIterator<{ data: Uint8Array; wire: number }> = {
      [Symbol.asyncIterator]() {
        return it;
      },
      next: () => {
        c.unacked += prevWire;
        prevWire = 0;
        const item = c.q.shift();
        if (item) {
          prevWire = item.wire;
          grant(c.q.length === 0);
          return Promise.resolve({ value: item, done: false });
        }
        grant(true);
        if (c.done) {
          this.calls.delete(id);
          return c.error ? Promise.reject(c.error) : Promise.resolve({ value: undefined, done: true });
        }
        return new Promise((resolve, reject) => {
          c.waiter = (r) => {
            if (!r.done) prevWire = r.value.wire;
            resolve(r);
          };
          c.rejecter = reject;
        });
      },
      return: () => {
        if (!c.done) this.send({ t: "cancel", id });
        c.done = true;
        this.calls.delete(id);
        if (c.waiter) {
          const w = c.waiter;
          c.waiter = c.rejecter = null;
          w({ value: undefined, done: true });
        }
        return Promise.resolve({ value: undefined, done: true });
      },
    };
    return it;
  }
}
