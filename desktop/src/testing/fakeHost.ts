// A fake host for tests: a real Connect server (h2c) on a unix socket, built
// from the generated HostService (and optional Vendor, Task, Interaction and
// Transcript services). It stands in for `fugue serve`.

import fs from "node:fs";
import http2 from "node:http2";
import os from "node:os";
import path from "node:path";
import { create } from "@bufbuild/protobuf";
import { type Code, ConnectError, type ServiceImpl } from "@connectrpc/connect";
import { connectNodeAdapter } from "@connectrpc/connect-node";
import { AccountService } from "../gen/fugue/accounts/v1/accounts_pb";
import { ApiClientService } from "../gen/fugue/apiclient/v1/apiclient_pb";
import { AppStateService } from "../gen/fugue/appstate/v1/appstate_pb";
import { DatabaseService } from "../gen/fugue/database/v1/database_pb";
import { ErrorDetailSchema } from "../gen/fugue/host/v1/error_detail_pb";
import type { SubscribeRequest, SubscribeResponse } from "../gen/fugue/host/v1/event_pb";
import type { ClientKind, HelloRequest, HelloResponse } from "../gen/fugue/host/v1/hello_pb";
import { HelloResponseSchema } from "../gen/fugue/host/v1/hello_pb";
import { HostService } from "../gen/fugue/host/v1/host_pb";
import { ShutdownResponseSchema } from "../gen/fugue/host/v1/shutdown_pb";
import { type HostStatusResponse, HostStatusResponseSchema } from "../gen/fugue/host/v1/status_pb";
import { InteractionService } from "../gen/fugue/interaction/v1/interaction_pb";
import { MemoryService } from "../gen/fugue/memory/v1/memory_pb";
import { SecretService } from "../gen/fugue/secrets/v1/secrets_pb";
import { SshConfigService } from "../gen/fugue/ssh/v1/ssh_pb";
import { ListTeamsResponseSchema, TaskService, type TeamSummary } from "../gen/fugue/tasks/v1/tasks_pb";
import { TranscriptService } from "../gen/fugue/transcript/v1/transcript_pb";
import { UiActionsService } from "../gen/fugue/uiactions/v1/uiactions_pb";
import { VaultService } from "../gen/fugue/vault/v1/vault_pb";
import { ListSessionsResponseSchema, VendorService, type VendorSession } from "../gen/fugue/vendors/v1/vendors_pb";
import { WorkItemService } from "../gen/fugue/workitems/v1/workitems_pb";
import { WorkspaceService } from "../gen/fugue/workspace/v1/workspace_pb";

/** An error as the real host sends it: a Connect code, a message and an ErrorDetail with the public code. */
export function hostError(message: string, code: Code, publicCode: string): ConnectError {
  return new ConnectError(message, code, undefined, [{ desc: ErrorDetailSchema, value: { code: publicCode } }]);
}

export interface FakeHostOptions {
  socketPath?: string;
  hello?: (req: HelloRequest, host: FakeHost) => HelloResponse | Promise<HelloResponse>;
  hostStatus?: (host: FakeHost) => HostStatusResponse | Promise<HostStatusResponse>;
  subscribe?: (req: SubscribeRequest, host: FakeHost) => AsyncIterable<SubscribeResponse>;
  sessions?: VendorSession[];
  teams?: TeamSummary[];
  /** Registers InteractionService with these handlers (unset methods are unimplemented). */
  interaction?: Partial<ServiceImpl<typeof InteractionService>>;
  /** Registers TranscriptService with these handlers (unset methods are unimplemented). */
  transcript?: Partial<ServiceImpl<typeof TranscriptService>>;
  /** Registers SecretService with these handlers (unset methods are unimplemented). */
  secrets?: Partial<ServiceImpl<typeof SecretService>>;
  /** Registers VaultService with these handlers (unset methods are unimplemented). */
  vault?: Partial<ServiceImpl<typeof VaultService>>;
  /** Overrides or adds VendorService handlers (registers the service even without `sessions`). */
  vendor?: Partial<ServiceImpl<typeof VendorService>>;
  /** Registers AccountService with these handlers (unset methods are unimplemented). */
  accounts?: Partial<ServiceImpl<typeof AccountService>>;
  /** Registers AppStateService with these handlers (unset methods are unimplemented). */
  appstate?: Partial<ServiceImpl<typeof AppStateService>>;
  /** Registers WorkspaceService with these handlers (unset methods are unimplemented). */
  workspace?: Partial<ServiceImpl<typeof WorkspaceService>>;
  /** Registers TaskService with these handlers (unset methods are unimplemented). */
  tasks?: Partial<ServiceImpl<typeof TaskService>>;
  /** Registers WorkItemService with these handlers (unset methods are unimplemented). */
  workitems?: Partial<ServiceImpl<typeof WorkItemService>>;
  /** Registers MemoryService with these handlers (unset methods are unimplemented). */
  memory?: Partial<ServiceImpl<typeof MemoryService>>;
  /** Registers SshConfigService with these handlers (unset methods are unimplemented). */
  ssh?: Partial<ServiceImpl<typeof SshConfigService>>;
  /** Registers ApiClientService with these handlers (unset methods are unimplemented). */
  apiclient?: Partial<ServiceImpl<typeof ApiClientService>>;
  /** Registers DatabaseService with these handlers (unset methods are unimplemented). */
  database?: Partial<ServiceImpl<typeof DatabaseService>>;
  /** Registers UiActionsService with these handlers (unset methods are unimplemented). */
  uiactions?: Partial<ServiceImpl<typeof UiActionsService>>;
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
    const hostImpl: Partial<ServiceImpl<typeof HostService>> = {
      hello(req) {
        host.hellos.push(req.clientKind);
        if (options.hello) return options.hello(req, host);
        return create(HelloResponseSchema, { apiVersion: "v1", hostVersion: "test-1" });
      },
      hostStatus() {
        if (options.hostStatus) return options.hostStatus(host);
        return create(HostStatusResponseSchema, { hostVersion: "test-1", incarnationId: "inc-test-1" });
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
    const vendorImpl: Partial<ServiceImpl<typeof VendorService>> = {
      listSessions() {
        return create(ListSessionsResponseSchema, { sessions: options.sessions ?? [] });
      },
    };
    const taskImpl: Partial<ServiceImpl<typeof TaskService>> = {
      listTeams() {
        return create(ListTeamsResponseSchema, { teams: options.teams ?? [] });
      },
    };
    const server = http2.createServer(
      connectNodeAdapter({
        routes: (router) => {
          router.service(HostService, hostImpl);
          if (options.sessions !== undefined || options.vendor) {
            router.service(VendorService, { ...vendorImpl, ...options.vendor });
          }
          if (options.workspace) router.service(WorkspaceService, options.workspace);
          if (options.accounts) router.service(AccountService, options.accounts);
          if (options.appstate) router.service(AppStateService, options.appstate);
          if (options.teams !== undefined || options.tasks) {
            router.service(TaskService, { ...(options.teams !== undefined ? taskImpl : {}), ...options.tasks });
          }
          if (options.apiclient) router.service(ApiClientService, options.apiclient);
          if (options.database) router.service(DatabaseService, options.database);
          if (options.interaction) router.service(InteractionService, options.interaction);
          if (options.transcript) router.service(TranscriptService, options.transcript);
          if (options.secrets) router.service(SecretService, options.secrets);
          if (options.vault) router.service(VaultService, options.vault);
          if (options.workitems) router.service(WorkItemService, options.workitems);
          if (options.memory) router.service(MemoryService, options.memory);
          if (options.ssh) router.service(SshConfigService, options.ssh);
          if (options.uiactions) router.service(UiActionsService, options.uiactions);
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
