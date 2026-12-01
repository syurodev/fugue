// Variant A proxy: connect-node client inside a single process (Electron main
// in the app, a forked Node process in the Node harness). It decodes every
// response into typed messages and has no flow control towards the renderer.
import net from "node:net";
import { create, fromBinary, type DescMethod, type DescMethodStreaming, type DescMethodUnary, type Message } from "@bufbuild/protobuf";
import { Code, ConnectError, type Transport } from "@connectrpc/connect";
import { createConnectTransport } from "@connectrpc/connect-node";
import { ClientKind, HelloRequestSchema } from "../gen/fugue/host/v1/hello_pb";
import { HostService } from "../gen/fugue/host/v1/host_pb";
import { TranscriptService } from "../gen/fugue/transcript/v1/transcript_pb";
import { WorkspaceService } from "../gen/fugue/workspace/v1/workspace_pb";
import { checkRequest, MAX_CONCURRENT_STREAMS } from "../shared/allowlist";

const methods = new Map<string, DescMethod>();
for (const svc of [HostService, TranscriptService, WorkspaceService]) {
  for (const m of svc.methods) methods.set(`/${svc.typeName}/${m.name}`, m);
}

export class ProxyA {
  private transport: Transport;
  private generation = 0;
  private helloGen = -1;
  private hello: Promise<void> | null = null;
  private open = 0;

  constructor(socketPath: string) {
    this.transport = createConnectTransport({
      baseUrl: "http://fugue",
      httpVersion: "2",
      useBinaryFormat: true,
      nodeOptions: {
        createConnection: () => {
          this.generation++;
          return net.connect(socketPath);
        },
      },
    });
  }

  private lookup(path: string, kind: "unary" | "stream", len: number): DescMethod {
    const why = checkRequest(path, kind, len);
    const m = methods.get(path);
    if (why || !m) throw new ConnectError(why ?? "unknown", Code.PermissionDenied);
    return m;
  }

  // Hello must be the first call on each new connection. The Hello call itself
  // opens the connection (generation++), so helloGen records the new one.
  private ensureHello(): Promise<void> {
    if (this.helloGen === this.generation && this.hello) return this.hello;
    const m = HostService.method.hello;
    const msg = create(HelloRequestSchema, { clientName: "fugue-desktop-spike", clientVersion: "0", supportedApiVersions: ["v1"], clientKind: ClientKind.APP });
    this.hello = this.transport.unary(m, undefined, undefined, undefined, msg).then(
      () => {
        this.helloGen = this.generation;
      },
      (e) => {
        this.hello = null;
        this.helloGen = -1;
        throw e;
      },
    );
    return this.hello;
  }

  async unary(path: string, bytes: Uint8Array): Promise<Message> {
    const m = this.lookup(path, "unary", bytes.length);
    await this.ensureHello();
    try {
      const r = await this.transport.unary(m as DescMethodUnary, undefined, undefined, undefined, fromBinary(m.input, bytes));
      return r.message as Message;
    } catch (e) {
      this.helloGen = -1;
      throw e;
    }
  }

  async stream(path: string, bytes: Uint8Array, onMessage: (m: Message) => void, signal: AbortSignal): Promise<void> {
    const m = this.lookup(path, "stream", bytes.length);
    if (this.open >= MAX_CONCURRENT_STREAMS) throw new ConnectError("too many streams", Code.ResourceExhausted);
    this.open++;
    try {
      await this.ensureHello();
      const req = fromBinary(m.input, bytes);
      const res = await this.transport.stream(m as DescMethodStreaming, signal, undefined, undefined, (async function* () { yield req; })());
      for await (const msg of res.message) onMessage(msg as Message);
    } catch (e) {
      this.helloGen = -1;
      throw e;
    } finally {
      this.open--;
    }
  }
}
