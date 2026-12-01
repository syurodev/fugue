// A fake host for tests: a real Connect server (h2c) on a unix socket, built
// from the generated HostService. It stands in for `fugue serve`.

import fs from "node:fs";
import http2 from "node:http2";
import os from "node:os";
import path from "node:path";
import { create } from "@bufbuild/protobuf";
import type { ServiceImpl } from "@connectrpc/connect";
import { connectNodeAdapter } from "@connectrpc/connect-node";
import type { SubscribeRequest, SubscribeResponse } from "../gen/fugue/host/v1/event_pb";
import type { ClientKind } from "../gen/fugue/host/v1/hello_pb";
import { HelloResponseSchema } from "../gen/fugue/host/v1/hello_pb";
import { HostService } from "../gen/fugue/host/v1/host_pb";
import { ShutdownResponseSchema } from "../gen/fugue/host/v1/shutdown_pb";
import { HostStatusResponseSchema } from "../gen/fugue/host/v1/status_pb";

export interface FakeHostOptions {
  socketPath?: string;
  subscribe?: (req: SubscribeRequest, host: FakeHost) => AsyncIterable<SubscribeResponse>;
}

/**
 * A directory for a unix socket. sun_path holds 104 bytes on macOS (108 on
 * Linux) and os.tmpdir() there is /var/folders/... or a long $TMPDIR, so when
 * a socket under it would not fit with room to spare, /tmp is used instead.
 */
export function shortTmpDir(): string {
  const dir = os.tmpdir();
  return Buffer.byteLength(path.join(dir, "fh-XXXXXX", "s")) <= 80 ? dir : "/tmp";
}

export class FakeHost {
  readonly hellos: ClientKind[] = [];
  shutdowns = 0;
  readonly subscribes: SubscribeRequest[] = [];
  /** Streams of Subscribe that ended because the client cancelled them. */
  cancelled = 0;
  private readonly sessions = new Set<http2.ServerHttp2Session>();

  private constructor(
    readonly socketPath: string,
    private readonly server: http2.Http2Server,
  ) {
    server.on("session", (session) => {
      this.sessions.add(session);
      session.on("close", () => this.sessions.delete(session));
    });
  }

  static async start(options: FakeHostOptions = {}): Promise<FakeHost> {
    const socketPath = options.socketPath ?? path.join(fs.mkdtempSync(path.join(shortTmpDir(), "fh-")), "s");
    fs.rmSync(socketPath, { force: true });
    let host: FakeHost;
    const impl: Partial<ServiceImpl<typeof HostService>> = {
      hello(req) {
        host.hellos.push(req.clientKind);
        return create(HelloResponseSchema, { apiVersion: "v1", hostVersion: "test-1" });
      },
      hostStatus() {
        return create(HostStatusResponseSchema, { hostVersion: "test-1" });
      },
      shutdown() {
        host.shutdowns++;
        return create(ShutdownResponseSchema, {});
      },
      async *subscribe(req, ctx) {
        host.subscribes.push(req);
        ctx.signal.addEventListener("abort", () => host.cancelled++);
        const source = options.subscribe?.(req, host);
        if (source) yield* source;
      },
    };
    const server = http2.createServer(
      connectNodeAdapter({
        routes: (router) => {
          router.service(HostService, impl);
        },
      }),
    );
    host = new FakeHost(socketPath, server);
    await new Promise<void>((resolve) => server.listen(socketPath, resolve));
    return host;
  }

  /** The host dies: every connection is destroyed with no end-stream envelope. */
  kill(): void {
    for (const session of this.sessions) session.destroy();
    this.server.close();
  }

  async stop(): Promise<void> {
    this.kill();
    fs.rmSync(path.dirname(this.socketPath), { recursive: true, force: true });
  }
}
