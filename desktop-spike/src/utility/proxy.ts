// Variant B proxy core: holds ONE h2c connection to the host socket, says
// Hello itself, and relays raw Connect bytes to a single attached port. It
// never decodes response messages. Backpressure is credit based: it stops
// reading an HTTP/2 stream when the port owner has not granted credit, so the
// HTTP/2 flow-control window (not a userland queue) holds the host back.
import http2 from "node:http2";
import net from "node:net";
import { monitorEventLoopDelay } from "node:perf_hooks";
import { create, toBinary } from "@bufbuild/protobuf";
import { ClientKind, HelloRequestSchema } from "../gen/fugue/host/v1/hello_pb";
import { checkRequest, MAX_CONCURRENT_STREAMS } from "../shared/allowlist";
import { FLUSH_BYTES, FLUSH_MS, INITIAL_CREDIT, type PortReq, type PortRes, type ProxyStats } from "../shared/protocol";

export interface PortLike {
  post(msg: PortRes): void;
  onMessage(cb: (msg: unknown) => void): void;
  onClose(cb: () => void): void;
  close(): void;
}

interface Stream {
  id: number;
  req: http2.ClientHttp2Stream;
  credit: number;
  pending: Buffer[];
  pendingBytes: number;
  timer: NodeJS.Timeout | null;
  ended: boolean;
  paused: boolean;
  lastFlush: number;
}

export interface ProxyOptions {
  socketPath: string;
  windowBytes?: number; // per-stream HTTP/2 receive window
  connWindowBytes?: number; // whole-connection receive window
  flushMs?: number;
  flushBytes?: number;
  /** Flush the first chunk after a quiet period at once, coalesce the rest. */
  leadingEdge?: boolean;
}

export class ProxyCore {
  private port: PortLike | null = null;
  private session: http2.ClientHttp2Session | null = null;
  private ready: Promise<http2.ClientHttp2Session> | null = null;
  private streams = new Map<number, Stream>();
  private bufferedMax = 0;
  private s = { bytesIn: 0, bytesOut: 0, flushes: 0, pauses: 0, rejected: 0 };
  private loop = monitorEventLoopDelay({ resolution: 5 });
  private sampler: NodeJS.Timeout;
  private flushMs: number;
  private flushBytes: number;

  constructor(private opts: ProxyOptions) {
    this.flushMs = opts.flushMs ?? FLUSH_MS;
    this.flushBytes = opts.flushBytes ?? FLUSH_BYTES;
    this.loop.enable();
    this.sampler = setInterval(() => this.sample(), 20);
    this.sampler.unref();
  }

  /** Attach the single renderer port. A newer port revokes the older one and
   * cancels its streams, so a leaked port stops working after re-attach. */
  attach(port: PortLike): void {
    this.detach();
    this.port = port;
    port.onMessage((m) => this.onReq(port, m));
    port.onClose(() => {
      if (this.port === port) this.detach();
    });
  }

  detach(): void {
    const old = this.port;
    this.port = null;
    for (const s of [...this.streams.values()]) this.cancel(s.id);
    old?.close();
  }

  stats(): ProxyStats {
    return {
      bufferedBytesMax: this.bufferedMax,
      ...this.s,
      loopDelayP99Ms: this.loop.percentile(99) / 1e6,
      loopDelayMaxMs: this.loop.max / 1e6,
      openStreams: this.streams.size,
    };
  }

  close(): void {
    clearInterval(this.sampler);
    this.loop.disable();
    this.detach();
    this.session?.destroy();
  }

  private sample(): void {
    let n = 0;
    for (const s of this.streams.values()) n += s.pendingBytes + s.req.readableLength;
    if (n > this.bufferedMax) this.bufferedMax = n;
  }

  private onReq(from: PortLike, raw: unknown): void {
    if (from !== this.port || typeof raw !== "object" || raw === null) return;
    const m = raw as PortReq;
    switch (m.t) {
      case "open":
        void this.open(m);
        return;
      case "credit":
        this.grant(m.id, m.bytes);
        return;
      case "cancel":
        if (Number.isInteger(m.id)) this.cancel(m.id);
        return;
      case "stats":
        this.port?.post({ t: "stats", stats: this.stats() });
        return;
    }
  }

  private fail(id: number, code: string, message: string): void {
    this.port?.post({ t: "err", id, code, message });
  }

  private async open(m: Extract<PortReq, { t: "open" }>): Promise<void> {
    const { id } = m;
    if (!Number.isInteger(id) || this.streams.has(id)) return;
    if (!(m.body instanceof Uint8Array)) return this.fail(id, "invalid_argument", "body");
    const why = checkRequest(m.path, m.stream ? "stream" : "unary", m.body.length);
    if (why) {
      this.s.rejected++;
      return this.fail(id, "permission_denied", why);
    }
    if (this.streams.size >= MAX_CONCURRENT_STREAMS) {
      this.s.rejected++;
      return this.fail(id, "resource_exhausted", "too_many_streams");
    }
    let session: http2.ClientHttp2Session;
    try {
      session = await this.ensure();
    } catch (e) {
      return this.fail(id, "unavailable", String((e as Error).message));
    }
    if (this.port === null || this.streams.has(id)) return;
    const body = m.stream ? Buffer.concat([Buffer.from([0, 0, 0, 0, 0]), m.body]) : Buffer.from(m.body);
    if (m.stream) body.writeUInt32BE(m.body.length, 1);
    const req = session.request({
      ":method": "POST",
      ":path": m.path,
      "content-type": m.stream ? "application/connect+proto" : "application/proto",
      "connect-protocol-version": "1",
      "connect-accept-encoding": "identity",
      "accept-encoding": "identity",
    });
    const s: Stream = { id, req, credit: INITIAL_CREDIT, pending: [], pendingBytes: 0, timer: null, ended: false, paused: false, lastFlush: 0 };
    this.streams.set(id, s);
    req.on("response", (h) => this.port?.post({ t: "head", id, status: Number(h[":status"] ?? 0) }));
    req.on("data", (c: Buffer) => this.onChunk(s, c));
    req.on("end", () => {
      s.ended = true;
      this.drain(s);
    });
    req.on("error", (e) => {
      this.fail(id, "unavailable", e.message);
      this.streams.delete(id);
    });
    req.on("close", () => {
      if (!s.ended && this.streams.has(id)) this.fail(id, "unavailable", "stream closed");
      if (s.pendingBytes === 0) this.streams.delete(id);
    });
    req.end(body);
  }

  private onChunk(s: Stream, c: Buffer): void {
    this.s.bytesIn += c.length;
    s.pending.push(c);
    s.pendingBytes += c.length;
    if (s.credit <= 0) {
      if (!s.paused) {
        s.paused = true;
        this.s.pauses++;
        s.req.pause();
      }
      return;
    }
    const sinceFlush = performance.now() - s.lastFlush;
    if (s.pendingBytes >= this.flushBytes || (this.opts.leadingEdge && !s.timer && sinceFlush >= this.flushMs)) this.flush(s);
    else if (!s.timer) s.timer = setTimeout(() => this.flush(s), this.opts.leadingEdge ? this.flushMs - sinceFlush : this.flushMs);
  }

  private flush(s: Stream): void {
    if (s.timer) {
      clearTimeout(s.timer);
      s.timer = null;
    }
    if (s.pendingBytes === 0 || s.credit <= 0 || !this.port) return;
    // One coalesced message; the receiver reassembles Connect envelopes.
    const buf = s.pending.length === 1 ? s.pending[0]! : Buffer.concat(s.pending);
    s.pending = [];
    s.credit -= buf.length;
    s.pendingBytes = 0;
    s.lastFlush = performance.now();
    this.s.bytesOut += buf.length;
    this.s.flushes++;
    this.port.post({ t: "data", id: s.id, buf: new Uint8Array(buf.buffer, buf.byteOffset, buf.length) });
    if (s.credit <= 0 && !s.paused && !s.ended) {
      s.paused = true;
      this.s.pauses++;
      s.req.pause();
    }
  }

  private drain(s: Stream): void {
    this.flush(s);
    if (s.ended && s.pendingBytes === 0) {
      this.port?.post({ t: "end", id: s.id });
      this.streams.delete(s.id);
    }
  }

  private grant(id: number, bytes: number): void {
    const s = this.streams.get(id);
    if (!s || !Number.isFinite(bytes) || bytes <= 0 || bytes > 64 * 1024 * 1024) return;
    s.credit += bytes;
    if (s.pendingBytes > 0) this.flush(s);
    this.drain(s);
    if (s.paused && s.credit > 0 && s.pendingBytes === 0) {
      s.paused = false;
      s.req.resume();
    }
  }

  private cancel(id: number): void {
    const s = this.streams.get(id);
    if (!s) return;
    if (s.timer) clearTimeout(s.timer);
    this.streams.delete(id);
    s.req.close(http2.constants.NGHTTP2_CANCEL);
  }

  private ensure(): Promise<http2.ClientHttp2Session> {
    if (this.session && !this.session.closed && !this.session.destroyed && this.ready) return this.ready;
    const session = http2.connect("http://fugue", {
      createConnection: () => net.connect(this.opts.socketPath),
      settings: { initialWindowSize: this.opts.windowBytes ?? 1 << 20 },
    });
    this.session = session;
    const drop = () => {
      if (this.session === session) {
        this.session = null;
        this.ready = null;
      }
      for (const s of [...this.streams.values()]) if (s.req.session === session) this.fail(s.id, "unavailable", "connection lost");
    };
    session.on("error", drop);
    session.on("close", drop);
    session.on("connect", () => session.setLocalWindowSize(this.opts.connWindowBytes ?? 4 << 20));
    this.ready = this.hello(session).then(() => session);
    this.ready.catch(() => {
      if (this.session === session) {
        this.session = null;
        this.ready = null;
      }
      session.destroy();
    });
    return this.ready;
  }

  /** Hello is sent by the proxy only, with the fixed kind `app`. */
  private hello(session: http2.ClientHttp2Session): Promise<void> {
    const body = toBinary(
      HelloRequestSchema,
      create(HelloRequestSchema, { clientName: "fugue-desktop-spike", clientVersion: "0", supportedApiVersions: ["v1"], clientKind: ClientKind.APP }),
    );
    return new Promise((resolve, reject) => {
      const req = session.request({ ":method": "POST", ":path": "/fugue.host.v1.HostService/Hello", "content-type": "application/proto", "connect-protocol-version": "1" });
      let status = 0;
      req.on("response", (h) => (status = Number(h[":status"] ?? 0)));
      req.resume();
      req.on("end", () => (status === 200 ? resolve() : reject(new Error(`hello status ${status}`))));
      req.on("error", reject);
      req.end(body);
    });
  }
}
