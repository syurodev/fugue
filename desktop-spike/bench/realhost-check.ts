// Correctness check against a real `fugue serve` socket (variants A and B):
// Hello as kind `app` works through the proxy, a Subscribe returns a snapshot,
// typed host errors come back, and a non-allowlisted call never reaches it.
import { fork } from "node:child_process";
import path from "node:path";
import { create, fromBinary, toBinary } from "@bufbuild/protobuf";
import { SubscribeRequestSchema, SubscribeResponseSchema } from "../src/gen/fugue/host/v1/event_pb";
import { TranscriptPageRequestSchema } from "../src/gen/fugue/transcript/v1/transcript_pb";
import { PortClient } from "../src/shared/portclient";
import type { PortRes } from "../src/shared/protocol";

const socket = process.argv[2]!;
const out: Record<string, unknown> = {};
const SUB = "/fugue.host.v1.HostService/Subscribe";
const PAGE = "/fugue.transcript.v1.TranscriptService/TranscriptPage";
const pageReq = toBinary(TranscriptPageRequestSchema, create(TranscriptPageRequestSchema, { sessionId: "no-such-session", limit: 5 }));
const subReq = toBinary(SubscribeRequestSchema, create(SubscribeRequestSchema, { topic: "host" }));

async function main() {
// B: raw relay + credit.
{
  const child = fork(path.join(process.cwd(), "dist/bench-proxy-child.js"), { env: { ...process.env, VARIANT: "B", SOCKET: socket }, serialization: "advanced" });
  const pc = new PortClient((m) => child.send(m));
  child.on("message", (m: PortRes) => pc.handle(m));
  await new Promise((r) => child.once("message", r));
  const b: Record<string, unknown> = {};
  for await (const { data } of pc.stream(SUB, subReq)) {
    const r = fromBinary(SubscribeResponseSchema, data);
    b.subscribeFirst = r.kind.case;
    b.snapshotSeq = r.kind.case === "snapshot" ? String(r.kind.value.sequence) : undefined;
    break;
  }
  b.page = await pc.unary(PAGE, pageReq).then((x) => `ok ${x.length} bytes`, (e) => `${e.code} ${e.rawMessage}`);
  b.shutdownDenied = await pc.unary("/fugue.host.v1.HostService/Shutdown", new Uint8Array(0)).then(() => "REACHED HOST", (e) => `${e.code} ${e.rawMessage}`);
  b.helloFromRendererDenied = await pc.unary("/fugue.host.v1.HostService/Hello", new Uint8Array(0)).then(() => "REACHED HOST", (e) => `${e.code} ${e.rawMessage}`);
  out.B = b;
  child.kill();
}
// A: connect-node.
{
  const child = fork(path.join(process.cwd(), "dist/bench-proxy-child.js"), { env: { ...process.env, VARIANT: "A", SOCKET: socket }, serialization: "advanced" });
  await new Promise((r) => child.once("message", r));
  const call = (m: object) => new Promise<any>((resolve) => {
    const rid = Math.random();
    const h = (x: any) => { if (x.rid === rid) { child.off("message", h); resolve(x); } };
    child.on("message", h);
    child.send({ ...m, rid });
  });
  const a: Record<string, unknown> = {};
  const p = await call({ t: "unary", path: PAGE, bytes: pageReq });
  a.page = p.t === "unary" ? "ok" : p.message;
  const s = await call({ t: "stream", path: SUB, bytes: subReq }).then(() => "first message or end seen");
  a.subscribe = s;
  const d = await call({ t: "unary", path: "/fugue.host.v1.HostService/Shutdown", bytes: new Uint8Array(0) });
  a.shutdownDenied = d.t === "err" ? d.message : "REACHED HOST";
  out.A = a;
  child.kill();
}
console.log(JSON.stringify(out, null, 1));
process.exit(0);
}
void main();
