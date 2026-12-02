import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { Code, ConnectError } from "@connectrpc/connect";
import { afterEach, describe, expect, it } from "vitest";
import { type SubscribeRequest, SubscribeRequestSchema, type SubscribeResponse, SubscribeResponseSchema } from "../gen/fugue/host/v1/event_pb";
import { ClientKind } from "../gen/fugue/host/v1/hello_pb";
import { HostStatusResponseSchema } from "../gen/fugue/host/v1/status_pb";
import type { PortResponse } from "../shared/protocol";
import { FakeHost } from "../testing/fakeHost";
import { newLink, openWindow, sleep, until } from "../testing/harness";
import type { HostLink } from "./link";
import { UntrustedHostError } from "./socket";

const HOST = "/fugue.host.v1.HostService";
const MiB = 1024 * 1024;

const event = (sequence: number, payloadBytes = 0): SubscribeResponse =>
  create(SubscribeResponseSchema, { kind: { case: "event", value: { sequence: BigInt(sequence), type: "t", payload: new Uint8Array(payloadBytes) } } });

const subscribeBody = (cursorSequence?: number) =>
  toBinary(
    SubscribeRequestSchema,
    create(SubscribeRequestSchema, { topic: "t", cursor: cursorSequence === undefined ? undefined : { topic: "t", sequence: BigInt(cursorSequence) } }),
  );

const seqOf = (payload: Uint8Array): number => {
  const { kind } = fromBinary(SubscribeResponseSchema, payload);
  return kind.case === "event" ? Number(kind.value.sequence) : -1;
};

const statusBody = new Uint8Array(0);

let host: FakeHost;
let link: HostLink | undefined;
const hosts: FakeHost[] = [];

async function startHost(subscribe?: (req: SubscribeRequest, host: FakeHost) => AsyncIterable<SubscribeResponse>, socketPath?: string): Promise<FakeHost> {
  host = await FakeHost.start({ subscribe, socketPath });
  hosts.push(host);
  return host;
}

afterEach(async () => {
  link?.close();
  link = undefined;
  for (const h of hosts.splice(0)) await h.stop();
});

describe("connection and Hello", () => {
  it("says Hello once with client kind app and shares the connection between windows", async () => {
    await startHost();
    link = newLink(() => host);
    const a = openWindow(link, 1);
    const b = openWindow(link, 2);
    const [ra, rb] = await Promise.all([a.client.unary(`${HOST}/HostStatus`, statusBody), b.client.unary(`${HOST}/HostStatus`, statusBody)]);
    expect(fromBinary(HostStatusResponseSchema, ra).hostVersion).toBe("test-1");
    expect(fromBinary(HostStatusResponseSchema, rb).hostVersion).toBe("test-1");
    expect(host.hellos).toEqual([ClientKind.APP]);
  });

  it("reports an unreachable host as unavailable", async () => {
    link = newLink(() => {
      throw new Error("no socket");
    });
    const w = openWindow(link, 1);
    await expect(w.client.unary(`${HOST}/HostStatus`, statusBody)).rejects.toMatchObject({ code: Code.Unavailable });
  });
});

describe("untrusted socket (ES-E02)", () => {
  it("refuses the connection and sends no byte when the trust check fails", async () => {
    await startHost();
    let dialled = 0;
    link = newLink(() => {
      dialled++;
      throw new UntrustedHostError("not_private_socket", "test");
    });
    const w = openWindow(link, 1);
    await expect(w.client.unary(`${HOST}/HostStatus`, statusBody)).rejects.toMatchObject({ code: Code.Unavailable });
    expect(dialled).toBe(1);
    expect(host.hellos).toHaveLength(0);
  });
});

describe("allowlist", () => {
  it("never lets a window reach Hello, Shutdown or an unknown method", async () => {
    await startHost();
    link = newLink(() => host);
    const w = openWindow(link, 1);
    await w.client.unary(`${HOST}/HostStatus`, statusBody);
    for (const path of [`${HOST}/Hello`, `${HOST}/Shutdown`, `${HOST}/AcquireHeavySlot`, `${HOST}/Nope`, "/fugue.vault.v1.VaultService/ExportRecoveryKey"]) {
      await expect(w.client.unary(path, statusBody)).rejects.toMatchObject({ code: Code.PermissionDenied });
    }
    // A listed method with the wrong call kind, and an oversized request.
    await expect(w.client.unary(`${HOST}/Subscribe`, subscribeBody())).rejects.toMatchObject({ code: Code.PermissionDenied });
    await expect(w.client.unary(`${HOST}/HostStatus`, new Uint8Array(1_000_000))).rejects.toMatchObject({ code: Code.PermissionDenied });
    expect(host.hellos).toHaveLength(1); // the hostlink's own
    expect(host.shutdowns).toBe(0);
    expect(link.stats().refused).toBe(7);
  });

  it("drops malformed messages without harm", async () => {
    await startHost();
    link = newLink(() => host);
    const w = openWindow(link, 1);
    for (const junk of [null, 5, "x", { t: "open" }, { t: "credit", id: 1, bytes: -1 }, { t: "nope", id: 1 }]) w.raw(junk);
    await expect(w.client.unary(`${HOST}/HostStatus`, statusBody)).resolves.toBeDefined();
  });
});

describe("backpressure (ES-E03)", () => {
  it("holds the host back when the consumer is slow and keeps the buffer under 16 MiB", async () => {
    const total = 200;
    let sent = 0;
    await startHost(async function* () {
      for (let i = 1; i <= total; i++) {
        sent = i;
        yield event(i, 512 * 1024);
      }
    });
    link = newLink(() => host);
    const w = openWindow(link, 1);
    const stream = w.client.stream(`${HOST}/Subscribe`, subscribeBody());
    await stream.next(); // one message read, then the consumer stalls

    await sleep(1500);
    const stalled = link.stats();
    expect(stalled.peakBufferedBytes).toBeLessThanOrEqual(16 * MiB);
    // 200 x 512 KiB = 100 MiB offered; the host was stopped far short of it.
    expect(sent).toBeLessThan(total / 2);
    const sentWhileStalled = sent;
    await sleep(500);
    expect(sent).toBe(sentWhileStalled); // and it stays stopped

    // The consumer wakes up: nothing was lost and the stream ends normally.
    let seen = 1;
    for (;;) {
      const r = await stream.next();
      if (r.done) break;
      seen++;
    }
    expect(seen).toBe(total);
    expect(link.stats().peakBufferedBytes).toBeLessThanOrEqual(16 * MiB);
  });

  it("holds the budget across many streams at once", async () => {
    await startHost(async function* () {
      for (let i = 1; i <= 30; i++) yield event(i, 512 * 1024);
    });
    link = newLink(() => host);
    const w = openWindow(link, 1);
    const streams = Array.from({ length: 12 }, () => w.client.stream(`${HOST}/Subscribe`, subscribeBody()));
    await Promise.all(streams.map((s) => s.next()));
    await sleep(1500);
    expect(link.stats().peakBufferedBytes).toBeLessThanOrEqual(16 * MiB);
    for (const s of streams) await s.return?.();
  });
});

describe("connection loss (ES-E04)", () => {
  const N = 30;
  const eventsFrom = (req: SubscribeRequest, onSent?: (seq: number, host: FakeHost) => void, host?: FakeHost) =>
    (async function* () {
      for (let seq = Number(req.cursor?.sequence ?? 0n) + 1; seq <= N; seq++) {
        yield event(seq, 1000);
        if (host) onSent?.(seq, host);
        await sleep(5);
      }
    })();

  it("reports a dead host as unavailable, then resumes by cursor without loss or repeat", async () => {
    await startHost((req, h) => eventsFrom(req, (seq, hh) => seq === 10 && hh.kill(), h));
    const socketPath = host.socketPath;
    link = newLink(() => host);
    const w = openWindow(link, 1);

    const got: number[] = [];
    const first = w.client.stream(`${HOST}/Subscribe`, subscribeBody());
    let failure: unknown;
    try {
      for (;;) {
        const r = await first.next();
        if (r.done) break;
        got.push(seqOf(r.value));
      }
    } catch (err) {
      failure = err;
    }
    // Not a normal end: the stream died without an end-stream envelope.
    expect(failure).toBeInstanceOf(ConnectError);
    expect((failure as ConnectError).code).toBe(Code.Unavailable);
    expect(got.length).toBeGreaterThan(0);
    expect(got.length).toBeLessThan(N);

    // The host comes back; the app re-subscribes with the last sequence it saw.
    await startHost((req) => eventsFrom(req), socketPath);
    const last = got.at(-1) as number;
    const second = w.client.stream(`${HOST}/Subscribe`, subscribeBody(last));
    for (;;) {
      const r = await second.next();
      if (r.done) break;
      got.push(seqOf(r.value));
    }
    expect(got).toEqual(Array.from({ length: N }, (_, i) => i + 1));
    expect(host.hellos).toEqual([ClientKind.APP]); // the new connection said Hello again
  });

  it("reports a connection lost before any response header as unavailable", async () => {
    await startHost(async function* (_req, h) {
      h.kill(); // before any write, so before the response headers
      await new Promise<void>(() => undefined);
      yield event(1);
    });
    link = newLink(() => host);
    const w = openWindow(link, 1);
    await expect(w.client.stream(`${HOST}/Subscribe`, subscribeBody()).next()).rejects.toMatchObject({ code: Code.Unavailable });
    expect(w.log.some((m) => m.t === "head")).toBe(false);
  });

  it("reports a connection lost after the response headers as unavailable", async () => {
    // The host dies only once the window has seen the head and the first data.
    let release: () => void = () => undefined;
    const observed = new Promise<void>((resolve) => {
      release = resolve;
    });
    await startHost(async function* (_req, h) {
      yield event(1);
      await observed;
      h.kill();
      await new Promise<void>(() => undefined); // never answers again
    });
    link = newLink(() => host);
    const log: PortResponse[] = [];
    const w = openWindow(link, 1, log);
    const stream = w.client.stream(`${HOST}/Subscribe`, subscribeBody());
    const first = await stream.next(); // the first message made it through
    expect(first.done).toBe(false);
    expect(log.some((m) => m.t === "head")).toBe(true);
    expect(log.some((m) => m.t === "data")).toBe(true);
    release();
    await expect(stream.next()).rejects.toMatchObject({ code: Code.Unavailable });
  });

  it("fails a unary call as unavailable when the host dies before it answers", async () => {
    await startHost();
    link = newLink(() => host);
    const w = openWindow(link, 1);
    await w.client.unary(`${HOST}/HostStatus`, statusBody);
    host.kill();
    await sleep(50);
    await expect(w.client.unary(`${HOST}/HostStatus`, statusBody)).rejects.toMatchObject({ code: Code.Unavailable });
  });
});

describe("window ports", () => {
  it("revokes the older port of a window when a newer one arrives and cancels its streams", async () => {
    await startHost(async function* () {
      for (let i = 1; ; i++) {
        yield event(i);
        await sleep(20);
      }
    });
    link = newLink(() => host);
    const old = openWindow(link, 1);
    const stream = old.client.stream(`${HOST}/Subscribe`, subscribeBody());
    await stream.next();

    const fresh = openWindow(link, 1);
    await until(() => old.closed);
    await expect(stream.next()).rejects.toMatchObject({ code: Code.Unavailable });
    await until(() => host.cancelled === 1);
    await expect(fresh.client.unary(`${HOST}/HostStatus`, statusBody)).resolves.toBeDefined();
    expect(link.stats().openStreams).toBe(0);
  });

  it("keeps the streams of other windows when one window is detached", async () => {
    await startHost(async function* () {
      for (let i = 1; i <= 1000; i++) {
        yield event(i);
        await sleep(10);
      }
    });
    link = newLink(() => host);
    const a = openWindow(link, 1);
    const b = openWindow(link, 2);
    const sa = a.client.stream(`${HOST}/Subscribe`, subscribeBody());
    const sb = b.client.stream(`${HOST}/Subscribe`, subscribeBody());
    await Promise.all([sa.next(), sb.next()]);
    link.detach(1);
    await until(() => a.closed);
    await expect(sb.next()).resolves.toMatchObject({ done: false });
    expect(host.hellos).toHaveLength(1);
  });
});
