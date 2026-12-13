// HostLink: the one connection from the desktop app to the host (ES-02,
// ES-10). It holds a single h2c connection to the host's unix socket, says
// Hello itself with client kind `app`, and multiplexes the streams of every
// window over it. Each window talks to it through its own MessagePort.
//
// It relays raw Connect bytes and never decodes a response. It reads envelope
// headers only, to know whether a stream ended with an end-stream envelope: a
// connection that dies mid-stream is reported as `unavailable`, never as a
// normal end (ES-E04).

import http2 from "node:http2";
import type net from "node:net";
import { create, toBinary } from "@bufbuild/protobuf";
import { ClientKind, HelloRequestSchema } from "../gen/fugue/host/v1/hello_pb";
import { checkRequest } from "../shared/allowlist";
import { EndStreamScanner, EnvelopeError, frame } from "../shared/envelope";
import {
  type CallKind,
  FLUSH_BYTES,
  FLUSH_INTERVAL_MS,
  INITIAL_CREDIT_BYTES,
  MAX_BUFFERED_BYTES,
  type PortRequest,
  type PortResponse,
  parsePortRequest,
  type WireCode,
} from "../shared/protocol";
import { type ActiveWorkCount, queryActiveWork } from "./activity";
import type { PortLike } from "./ports";
import { type PumpClock, StreamPump } from "./pump";
import { type UnaryAnswer, unaryRaw } from "./unary";

const HELLO_PATH = "/fugue.host.v1.HostService/Hello";
const HELLO_TIMEOUT_MS = 10_000;
const MAX_STREAMS_PER_WINDOW = 64;
const STREAM_WINDOW_BYTES = 1024 * 1024;
const CONNECTION_WINDOW_BYTES = 4 * 1024 * 1024;
/** The hostlink pauses every stream once it holds this much, well under the hard ceiling. */
const PAUSE_AT_BYTES = MAX_BUFFERED_BYTES / 2;

export class HelloRefusedError extends Error {
  override readonly name = "HelloRefusedError";
  constructor(
    readonly wireCode: WireCode,
    message: string,
  ) {
    super(message);
  }
}

export interface HostLinkOptions {
  /** Opens a connection to the host socket. Called again after a connection is lost. */
  dial(): Promise<net.Socket>;
  clientName: string;
  clientVersion: string;
  /** Client kind sent in Hello. Defaults to ClientKind.APP. */
  clientKind?: ClientKind;
  onConnect?: () => void;
  onDisconnect?: () => void;
  /** Looks at a window's open request after the allowlist; a reason string refuses it as permission_denied, null lets it through. */
  requestGuard?(windowId: number, path: string, body: Uint8Array): string | null;
  clock?: PumpClock;
  flushIntervalMs?: number;
  flushBytes?: number;
  initialCredit?: number;
}

export interface HostLinkStats {
  /** Bytes held now for all windows: coalescing buffers plus HTTP/2 stream buffers. */
  bufferedBytes: number;
  /** Highest value of bufferedBytes seen since the start. */
  peakBufferedBytes: number;
  openStreams: number;
  refused: number;
}

interface Call {
  readonly id: number;
  readonly window: WindowState;
  readonly kind: CallKind;
  req: http2.ClientHttp2Stream | null;
  pump: StreamPump | null;
  scanner: EndStreamScanner | null;
  status: number;
  failure: { code: WireCode; message: string } | null;
  cancelled: boolean;
}

interface WindowState {
  readonly id: number;
  readonly port: PortLike;
  readonly calls: Map<number, Call>;
  revoked: boolean;
}

const systemClock: PumpClock = {
  now: () => performance.now(),
  setTimeout: (fn, ms) => setTimeout(fn, ms),
  clearTimeout: (handle) => clearTimeout(handle as NodeJS.Timeout),
};

export class HostLink {
  private readonly windows = new Map<number, WindowState>();
  private session: http2.ClientHttp2Session | null = null;
  private ready: Promise<http2.ClientHttp2Session> | null = null;
  private peak = 0;
  private refused = 0;
  private readonly clock: PumpClock;

  constructor(private readonly o: HostLinkOptions) {
    this.clock = o.clock ?? systemClock;
  }

  /**
   * Gives a window its port. A newer port of the same window revokes the older
   * one: its streams are cancelled and its end is closed (desktop-shell §4).
   */
  attach(windowId: number, port: PortLike): void {
    this.detach(windowId);
    const win: WindowState = { id: windowId, port, calls: new Map(), revoked: false };
    this.windows.set(windowId, win);
    port.onMessage((data) => this.onMessage(win, data));
    port.onClose(() => {
      if (this.windows.get(windowId) === win) this.detach(windowId);
    });
  }

  /** Revokes the window's port and cancels its streams. */
  detach(windowId: number): void {
    const win = this.windows.get(windowId);
    if (!win) return;
    this.windows.delete(windowId);
    win.revoked = true;
    for (const call of [...win.calls.values()]) this.cancel(call);
    win.port.close();
  }

  stats(): HostLinkStats {
    return { bufferedBytes: this.buffered(), peakBufferedBytes: this.peak, openStreams: this.openStreams(), refused: this.refused };
  }

  isConnected(): boolean {
    return this.session !== null && !this.session.closed && !this.session.destroyed;
  }

  async ensureConnected(): Promise<void> {
    await this.ensure();
  }

  async queryActiveWork(timeoutMs?: number): Promise<ActiveWorkCount> {
    return queryActiveWork(this.session, timeoutMs);
  }

  /** A unary call of the hostlink's own, on this connection; no window is involved and the allowlist does not apply. Null when it failed. */
  async callUnary(path: string, body: Uint8Array, timeoutMs: number, maxBytes: number): Promise<UnaryAnswer | null> {
    let session: http2.ClientHttp2Session;
    try {
      session = await this.ensure();
    } catch {
      return null;
    }
    return unaryRaw(session, path, body, timeoutMs, maxBytes);
  }

  /** Drops the current host HTTP/2 lease without closing attached window ports. */
  dropConnection(): void {
    const session = this.session;
    this.session = null;
    this.ready = null;
    session?.destroy();
  }

  close(): void {
    for (const id of [...this.windows.keys()]) this.detach(id);
    this.dropConnection();
  }

  private onMessage(win: WindowState, data: unknown): void {
    if (win.revoked) return;
    const m = parsePortRequest(data);
    if (!m) return;
    switch (m.t) {
      case "open":
        void this.open(win, m);
        return;
      case "credit":
        win.calls.get(m.id)?.pump?.grant(m.bytes);
        return;
      case "cancel": {
        const call = win.calls.get(m.id);
        if (call) this.cancel(call);
        return;
      }
    }
  }

  private send(win: WindowState, message: PortResponse): void {
    if (!win.revoked) win.port.post(message);
  }

  private refuse(win: WindowState, id: number, code: WireCode, message: string): void {
    this.refused++;
    this.send(win, { t: "error", id, code, message });
  }

  private async open(win: WindowState, m: Extract<PortRequest, { t: "open" }>): Promise<void> {
    if (win.calls.has(m.id)) return;
    const why = checkRequest(m.path, m.kind, m.body.length);
    if (why) return this.refuse(win, m.id, "permission_denied", why);
    const guarded = this.o.requestGuard?.(win.id, m.path, m.body);
    if (guarded) return this.refuse(win, m.id, "permission_denied", guarded);
    if (win.calls.size >= MAX_STREAMS_PER_WINDOW) return this.refuse(win, m.id, "resource_exhausted", "too_many_streams");

    const call: Call = { id: m.id, window: win, kind: m.kind, req: null, pump: null, scanner: null, status: 0, failure: null, cancelled: false };
    win.calls.set(m.id, call);
    let session: http2.ClientHttp2Session;
    try {
      session = await this.ensure();
    } catch (err) {
      win.calls.delete(m.id);
      const code = err instanceof HelloRefusedError ? err.wireCode : "unavailable";
      this.send(win, { t: "error", id: m.id, code, message: messageOf(err) });
      return;
    }
    if (call.cancelled) return;

    const streaming = m.kind === "stream";
    const req = session.request({
      ":method": "POST",
      ":path": m.path,
      "content-type": streaming ? "application/connect+proto" : "application/proto",
      "connect-protocol-version": "1",
      "connect-accept-encoding": "identity",
      "accept-encoding": "identity",
    });
    call.req = req;
    call.pump = new StreamPump({
      source: { pause: () => req.pause(), resume: () => req.resume(), buffered: () => req.readableLength },
      emit: (buf) => this.send(win, { t: "data", id: m.id, buf }),
      clock: this.clock,
      initialCredit: this.o.initialCredit ?? INITIAL_CREDIT_BYTES,
      flushIntervalMs: this.o.flushIntervalMs ?? FLUSH_INTERVAL_MS,
      flushBytes: this.o.flushBytes ?? FLUSH_BYTES,
      overBudget: () => this.buffered() >= PAUSE_AT_BYTES,
      onRelief: () => this.relieve(),
      onDrained: () => this.drained(call),
    });

    req.on("response", (headers) => {
      call.status = Number(headers[":status"] ?? 0);
      // Only a 200 streaming response carries envelopes; an error answer is
      // one plain JSON body.
      call.scanner = streaming && call.status === 200 ? new EndStreamScanner() : null;
      this.send(win, { t: "head", id: m.id, status: call.status });
    });
    req.on("data", (chunk: Buffer) => this.onData(call, chunk));
    req.on("end", () => call.pump?.finish());
    req.on("error", (err) => this.lose(call, messageOf(err)));
    req.on("close", () => {
      // 'close' without 'end' is an abort: the connection or stream died.
      if (!call.cancelled && win.calls.get(m.id) === call && !req.readableEnded) this.lose(call, "connection lost");
    });
    req.end(streaming ? frame(0, m.body) : m.body);
  }

  private onData(call: Call, chunk: Buffer): void {
    if (call.cancelled || call.failure) return;
    try {
      call.scanner?.push(chunk);
    } catch (err) {
      if (err instanceof EnvelopeError) {
        this.send(call.window, { t: "error", id: call.id, code: "resource_exhausted", message: err.message });
        this.cancel(call);
        return;
      }
      throw err;
    }
    call.pump?.push(chunk);
    this.peak = Math.max(this.peak, this.buffered());
  }

  /** The HTTP/2 stream is gone without a clean end: deliver what is held, then fail. */
  private lose(call: Call, message: string): void {
    if (call.cancelled || call.failure) return;
    call.failure = { code: "unavailable", message };
    if (call.pump) call.pump.finish();
    else this.drained(call);
  }

  /** Every byte of the call has been delivered; tell the window how it ended. */
  private drained(call: Call): void {
    if (call.cancelled) return;
    let failure = call.failure;
    if (!failure && call.status === 0) {
      // The stream ended before any response header: nothing answered.
      failure = { code: "unavailable", message: "connection lost before the response" };
    }
    if (!failure && call.scanner && !call.scanner.sawEnd) {
      // A Connect stream always ends with an end-stream envelope. A bare end
      // of the HTTP/2 stream means the connection died (the host was killed).
      failure = { code: "unavailable", message: "stream ended without an end-stream envelope" };
    }
    this.send(call.window, failure ? { t: "error", id: call.id, ...failure } : { t: "end", id: call.id });
    this.forget(call);
  }

  private cancel(call: Call): void {
    if (call.cancelled) return;
    call.cancelled = true;
    call.pump?.stop();
    if (call.req && !call.req.closed && !call.req.destroyed) call.req.close(http2.constants.NGHTTP2_CANCEL);
    this.forget(call);
    this.relieve();
  }

  private forget(call: Call): void {
    if (call.window.calls.get(call.id) === call) call.window.calls.delete(call.id);
  }

  private relieve(): void {
    for (const win of this.windows.values()) for (const call of win.calls.values()) call.pump?.maybeResume();
  }

  private buffered(): number {
    let total = 0;
    for (const win of this.windows.values()) {
      for (const call of win.calls.values()) total += (call.pump?.held ?? 0) + (call.req?.readableLength ?? 0);
    }
    return total;
  }

  private openStreams(): number {
    let n = 0;
    for (const win of this.windows.values()) n += win.calls.size;
    return n;
  }

  /** The shared connection, opened (and greeted) on first use and after a loss. */
  private ensure(): Promise<http2.ClientHttp2Session> {
    if (this.ready && this.session && !this.session.closed && !this.session.destroyed) return this.ready;
    const ready = this.connect();
    this.ready = ready;
    return ready;
  }

  private async connect(): Promise<http2.ClientHttp2Session> {
    const socket = await this.o.dial();
    const session = http2.connect("http://fugue", {
      createConnection: () => socket,
      settings: { initialWindowSize: STREAM_WINDOW_BYTES },
    });
    this.session = session;
    let greeted = false;
    const drop = () => {
      if (this.session === session) {
        this.session = null;
        this.ready = null;
        if (greeted) this.o.onDisconnect?.();
      }
    };
    session.on("error", drop);
    session.on("close", drop);
    session.on("connect", () => session.setLocalWindowSize(CONNECTION_WINDOW_BYTES));
    try {
      await this.hello(session);
      greeted = true;
      this.o.onConnect?.();
    } catch (err) {
      drop();
      session.destroy();
      throw err;
    }
    return session;
  }

  /** Hello is sent here and only here, with the configured client kind (defaults to `app`). */
  private hello(session: http2.ClientHttp2Session): Promise<void> {
    const body = toBinary(
      HelloRequestSchema,
      create(HelloRequestSchema, {
        clientName: this.o.clientName,
        clientVersion: this.o.clientVersion,
        supportedApiVersions: ["v1"],
        clientKind: this.o.clientKind ?? ClientKind.APP,
      }),
    );
    return new Promise((resolve, reject) => {
      let settled = false;
      const done = (err?: Error) => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        if (err) reject(err);
        else resolve();
      };
      const req = session.request({ ":method": "POST", ":path": HELLO_PATH, "content-type": "application/proto", "connect-protocol-version": "1" });
      const timer = setTimeout(() => {
        req.close(http2.constants.NGHTTP2_CANCEL);
        done(new Error("hello timed out"));
      }, HELLO_TIMEOUT_MS);
      let status = 0;
      const chunks: Buffer[] = [];
      let total = 0;
      req.on("response", (headers) => {
        status = Number(headers[":status"] ?? 0);
      });
      req.on("data", (chunk: Buffer) => {
        if (status !== 200 && total < 4096) {
          total += chunk.length;
          chunks.push(chunk);
        }
      });
      req.on("end", () => {
        if (status === 200) {
          done();
          return;
        }
        const detail = parseHelloError(Buffer.concat(chunks), status);
        const wireCode: WireCode = status === 412 ? "failed_precondition" : "unavailable";
        done(new HelloRefusedError(wireCode, detail));
      });
      req.on("error", (err) => done(err instanceof Error ? err : new Error(String(err))));
      req.on("close", () => done(new Error("hello did not complete")));
      req.end(body);
    });
  }
}

function parseHelloError(bytes: Uint8Array, status: number): string {
  if (bytes.length > 0) {
    try {
      const parsed = JSON.parse(new TextDecoder().decode(bytes)) as { code?: unknown; message?: unknown };
      if (typeof parsed.message === "string" && parsed.message !== "") {
        return `hello refused (${typeof parsed.code === "string" ? parsed.code : `status ${status}`}): ${parsed.message}`;
      }
    } catch {
      // ignore non-JSON body
    }
  }
  return `hello refused with status ${status}`;
}

function messageOf(err: unknown): string {
  return err instanceof Error ? err.message : String(err);
}
