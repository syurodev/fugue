// A stateful in-memory API client host (FUG-351): the collection files, the environments, the active environment, the secret names and
// the workspace's roots, behind a real Connect router transport. The Playwright preview (`preview/apiPreview.tsx`) and the component
// tests (`modules/api/*.test.tsx`) use this same one, so the screens are driven the way the real host answers them: a write carries the
// stamp it read, a stale one is a conflict, and a secret variable has a name.
//
// One answer is deliberately wrong: ListEnvironments returns FAKE_SECRET_SENTINEL as the value of every secret variable, which the
// real host never does. A screen that ever showed or kept that value would show the sentinel, so the tests that look for it can fail.
// The recording keeps what was written as names and booleans, never a value.

import { create, type MessageInitShape } from "@bufbuild/protobuf";
import { Code, ConnectError, createRouterTransport, type Transport } from "@connectrpc/connect";
import {
  ApiClientService,
  ApiEnvironmentSchema,
  ApiFolderSchema,
  type ApiRequest,
  DeleteEnvironmentResponseSchema,
  DeleteRequestResponseSchema,
  GetActiveEnvironmentResponseSchema,
  GetRequestResponseSchema,
  ListCollectionsResponseSchema,
  ListEnvironmentsResponseSchema,
  MoveRequestResponseSchema,
  SaveEnvironmentResponseSchema,
  SaveRequestResponseSchema,
  SetActiveEnvironmentResponseSchema,
} from "../../gen/fugue/apiclient/v1/apiclient_pb";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import { SubscribeResponseSchema } from "../../gen/fugue/host/v1/event_pb";
import { HostService } from "../../gen/fugue/host/v1/host_pb";
import { HostStatusResponseSchema } from "../../gen/fugue/host/v1/status_pb";
import { ListSecretsResponseSchema, SecretScopeKind, SecretService } from "../../gen/fugue/secrets/v1/secrets_pb";
import { GetWorkspaceResponseSchema, ListWorkspacesResponseSchema, WorkspaceService, WorkspaceSummarySchema } from "../../gen/fugue/workspace/v1/workspace_pb";
import { type ApiFakeSendControl, type ApiFakeSendRecord, createFakeSender } from "./apiFakeSend";

const ROOT = ".fugue/api";

/** What this fake puts in the value of a secret variable, to prove no view displays or stores it. */
export const FAKE_SECRET_SENTINEL = "hunter2-SENTINEL";

export interface FakeRequestSeed {
  readonly path: string;
  readonly name: string;
  readonly method: string;
  readonly url?: string;
  readonly headers?: readonly { readonly key: string; readonly value: string; readonly enabled?: boolean }[];
  readonly body?: { readonly kind: string; readonly text: string };
  readonly auth?: { readonly type: string; readonly token?: string };
  readonly variables?: readonly { readonly name: string; readonly value: string }[];
}

export interface ApiFakeSeed {
  readonly requests: readonly FakeRequestSeed[];
  readonly environments: readonly (MessageInitShape<typeof ApiEnvironmentSchema> & { readonly file: string })[];
  readonly secrets: readonly { readonly name: string; readonly scope: "global" | "workspace" }[];
  readonly active?: string;
  /** False leaves the workspace without a root to write to. */
  readonly writableRoot?: boolean;
  /** Request files the listing reports as unreadable. */
  readonly brokenRequests?: readonly string[];
  /** Environment files the listing reports as unreadable. */
  readonly brokenEnvironments?: readonly string[];
  /** Groups of request files that carry one id. */
  readonly duplicateIds?: readonly { readonly id: string; readonly paths: readonly string[] }[];
  /** Secret bindings the user already approved, as `[environment, variable]`; the secret is the one the environment names. */
  /** Folders with a collection file: the host applies them from the root down under every request below them. */
  readonly folders?: readonly {
    readonly dir: string;
    readonly name: string;
    readonly variables?: readonly { readonly name: string; readonly value: string }[];
    readonly auth?: { readonly type: string; readonly token?: string };
    readonly headers?: readonly { readonly key: string; readonly value: string }[];
  }[];
  readonly approvedBindings?: readonly (readonly [string, string])[];
}

export interface ApiFakeRecord {
  readonly saves: { path: string; name: string; baseVersion: string }[];
  readonly moves: { from: string; to: string }[];
  readonly deletes: string[];
  readonly actives: string[];
  /** Every environment write, by what it holds: the secret variables' names and the number of non-secret values, never a value. */
  readonly environmentSaves: {
    name: string;
    label: string;
    version: string;
    origins: string[];
    warn: boolean | undefined;
    secrets: { name: string; secretRef: string; sentValue: boolean }[];
    plainVariables: string[];
  }[];
  readonly environmentDeletes: string[];
  /** The paths GetRequest was asked for, in order: the search's URL reads. */
  readonly reads: string[];
  /** The most GetRequest calls that were in flight at once. */
  maxParallelReads: number;
  /** How many times each read was answered: ListCollections, ListEnvironments. */
  readonly lists: { collections: number; environments: number };
  readonly send: ApiFakeSendRecord;
}

export interface ApiFakeControl {
  /** The next ListCollections fails with this host code (a public code), once. */
  failNextList(): void;
  /** The next SaveRequest, MoveRequest or DeleteRequest fails as if the host were unreachable, once. */
  failNextWrite(): void;
  /** The next GetRequest fails as if the host were unreachable, once. */
  failNextRead(): void;
  /** The next ListEnvironments fails, once. */
  failNextEnvironments(): void;
  /** Changes a request's file on disk behind the screen's back: its stamp moves on. */
  touch(path: string): void;
  readonly send: ApiFakeSendControl;
}

export interface ApiFakeHost {
  readonly transport: Transport;
  readonly record: ApiFakeRecord;
  readonly control: ApiFakeControl;
  /** The paths of the request files now, sorted. */
  paths(): string[];
  /** The request a path holds now, for a test that asks what a save wrote. */
  request(path: string): ApiRequest | undefined;
}

function hostError(code: Code, publicCode: string): ConnectError {
  return new ConnectError("fake host refusal", code, undefined, [{ desc: ErrorDetailSchema, value: { code: publicCode } }]);
}

interface Stored {
  request: ApiRequest;
  version: number;
}

export function createApiFakeHost(seed: ApiFakeSeed): ApiFakeHost {
  let counter = 0;
  const nextVersion = () => ++counter;
  const files = new Map<string, Stored>();
  const environments = new Map<string, { environment: MessageInitShape<typeof ApiEnvironmentSchema> | undefined; version: number }>();
  let active = seed.active ?? "";
  let failList = false;
  let failEnvironments = false;
  let failWrite = false;
  const refuseWrite = () => {
    if (!failWrite) return;
    failWrite = false;
    throw hostError(Code.Unavailable, "host.unavailable");
  };
  let failRead = false;
  let parallelReads = 0;
  const secretNames = new Set(seed.secrets.map((x) => x.name));
  const sender = createFakeSender({
    stored: (path) => files.get(path)?.request,
    folders: (path) => folderRecords(path),
    environment: (name) => {
      const found = environments.get(name)?.environment;
      return found ? { environment: create(ApiEnvironmentSchema, found) } : undefined;
    },
    active: () => active,
    secretNames,
    approved: (seed.approvedBindings ?? []).flatMap(([env, variable]) => {
      const v = seed.environments.find((e) => e.file === env)?.variables?.find((x) => x.name === variable && x.secret);
      return v ? [`${env}\u0000${variable}\u0000${v.secretRef}\u0000${v.secretScope}`] : [];
    }),
  });
  const record: ApiFakeRecord = {
    saves: [],
    moves: [],
    deletes: [],
    actives: [],
    environmentSaves: [],
    environmentDeletes: [],
    reads: [],
    maxParallelReads: 0,
    lists: { collections: 0, environments: 0 },
    send: sender.record,
  };

  const folderRecords = (requestPath: string) => {
    const dir = requestPath.slice(0, Math.max(0, requestPath.lastIndexOf("/")));
    return (seed.folders ?? [])
      .filter((f) => dir === f.dir || dir.startsWith(`${f.dir}/`))
      .sort((a, b) => a.dir.length - b.dir.length)
      .map((f) =>
        create(ApiFolderSchema, {
          schema: 1,
          name: f.name,
          variables: [...(f.variables ?? [])],
          auth: f.auth ? { type: f.auth.type, token: f.auth.token ?? "" } : undefined,
          headers: [...(f.headers ?? [])],
        }),
      );
  };

  const asRequest = (r: FakeRequestSeed, id: string): ApiRequest =>
    ({
      schema: 1,
      id,
      name: r.name,
      description: "",
      protocol: "http",
      auth: r.auth ? { type: r.auth.type, token: r.auth.token ?? "" } : undefined,
      target: {
        case: "http",
        value: {
          method: r.method,
          url: r.url ?? "",
          query: [],
          headers: [...(r.headers ?? [])],
          body: r.body ? { kind: r.body.kind, text: r.body.text } : undefined,
        },
      },
      extract: [],
      assert: [],
      variables: [...(r.variables ?? [])],
    }) as unknown as ApiRequest;
  for (const [i, r] of seed.requests.entries())
    files.set(r.path, { request: asRequest(r, `00000000-0000-4000-8000-${String(i + 1).padStart(12, "0")}`), version: nextVersion() });
  for (const e of seed.environments) {
    const { file, ...environment } = e;
    environments.set(file, { environment, version: nextVersion() });
  }

  const stamp = (version: number) => ({ version: `v${version}`, size: 1n, mtimeNs: BigInt(version) });
  const record_ = (path: string, stored: Stored) => ({ path, stamp: stamp(stored.version), request: stored.request });
  const methodOf = (r: ApiRequest) => (r.target.case === "http" ? r.target.value.method : "");
  const requireFile = (path: string): Stored => {
    const found = files.get(path);
    if (!found) throw hostError(Code.NotFound, "apiclient.not_found");
    return found;
  };
  const checkVersion = (stored: Stored, base: string) => {
    if (base !== `v${stored.version}`) throw hostError(Code.Aborted, "apiclient.conflict");
  };

  const transport = createRouterTransport(({ service }) => {
    service(HostService, {
      hostStatus: () => create(HostStatusResponseSchema, { hostVersion: "preview-1", incarnationId: "inc-preview" }),
      async *subscribe() {
        yield create(SubscribeResponseSchema, { kind: { case: "snapshot", value: { sequence: 1n, incarnationId: "inc-preview", state: new Uint8Array() } } });
      },
    });
    service(WorkspaceService, {
      listWorkspaces: () => create(ListWorkspacesResponseSchema, { workspaces: [create(WorkspaceSummarySchema, { id: "ws-fugue", name: "fugue-harness" })] }),
      getWorkspace: () =>
        create(GetWorkspaceResponseSchema, {
          workspace: {
            id: "ws-fugue",
            name: "fugue-harness",
            roots:
              seed.writableRoot === false
                ? [{ name: "docs", path: "/home/dev/docs", access: "ro" }]
                : [{ name: "main", path: "/home/dev/fugue-harness", access: "rw" }],
          },
        }),
    });
    service(SecretService, {
      listSecrets: () =>
        create(ListSecretsResponseSchema, {
          secrets: seed.secrets.map((s, i) => ({
            secretId: `sec-${i}`,
            name: s.name,
            scopeKind: s.scope === "workspace" ? SecretScopeKind.WORKSPACE : SecretScopeKind.GLOBAL,
            scopeId: s.scope === "workspace" ? "ws-fugue" : "",
          })),
        }),
    });
    service(ApiClientService, {
      listCollections: () => {
        record.lists.collections++;
        if (failList) {
          failList = false;
          throw hostError(Code.Unavailable, "host.unavailable");
        }
        return create(ListCollectionsResponseSchema, {
          folders: (seed.folders ?? []).map((f) => ({
            path: `${f.dir}/collection.yaml`,
            folder: create(ApiFolderSchema, {
              schema: 1,
              name: f.name,
              variables: [...(f.variables ?? [])],
              auth: f.auth ? { type: f.auth.type, token: f.auth.token ?? "" } : undefined,
              headers: [...(f.headers ?? [])],
            }),
          })),
          brokenFiles: (seed.brokenRequests ?? []).map((path) => ({ path, line: 1, code: "apiclient.invalid_file", message: "unreadable" })),
          duplicateIds: (seed.duplicateIds ?? []).map((d) => ({ id: d.id, paths: [...d.paths] })),
          requests: [...files].map(([path, s]) => ({
            path,
            id: s.request.id,
            name: s.request.name,
            protocol: s.request.protocol,
            method: methodOf(s.request),
            stamp: stamp(s.version),
          })),
        });
      },
      getRequest: async (req) => {
        record.reads.push(req.path);
        if (failRead) {
          failRead = false;
          throw hostError(Code.Unavailable, "host.unavailable");
        }
        parallelReads++;
        record.maxParallelReads = Math.max(record.maxParallelReads, parallelReads);
        // A real read takes time; the pause is what lets reads overlap.
        await new Promise((resolve) => setTimeout(resolve, 2));
        parallelReads--;
        return create(GetRequestResponseSchema, { record: record_(req.path, requireFile(req.path)) });
      },
      saveRequest: (req) => {
        refuseWrite();
        record.saves.push({ path: req.path, name: req.request?.name ?? "", baseVersion: req.baseVersion });
        const existing = files.get(req.path);
        if (existing) checkVersion(existing, req.baseVersion);
        else if (req.baseVersion !== "") throw hostError(Code.NotFound, "apiclient.not_found");
        const incoming = req.request as ApiRequest;
        const id = incoming.id !== "" ? incoming.id : `00000000-0000-4000-9000-${String(nextVersion()).padStart(12, "0")}`;
        const stored: Stored = { request: { ...incoming, id } as ApiRequest, version: nextVersion() };
        files.set(req.path, stored);
        return create(SaveRequestResponseSchema, { record: record_(req.path, stored) });
      },
      deleteRequest: (req) => {
        refuseWrite();
        record.deletes.push(req.path);
        checkVersion(requireFile(req.path), req.baseVersion);
        files.delete(req.path);
        return create(DeleteRequestResponseSchema, {});
      },
      moveRequest: (req) => {
        refuseWrite();
        record.moves.push({ from: req.fromPath, to: req.toPath });
        const stored = requireFile(req.fromPath);
        checkVersion(stored, req.baseVersion);
        if (files.has(req.toPath)) throw hostError(Code.AlreadyExists, "apiclient.conflict");
        files.delete(req.fromPath);
        const moved = { ...stored, version: nextVersion() };
        files.set(req.toPath, moved);
        return create(MoveRequestResponseSchema, { record: record_(req.toPath, moved) });
      },
      listEnvironments: () => {
        record.lists.environments++;
        if (failEnvironments) {
          failEnvironments = false;
          throw hostError(Code.Unavailable, "host.unavailable");
        }
        return create(ListEnvironmentsResponseSchema, {
          brokenFiles: (seed.brokenEnvironments ?? []).map((path) => ({ path, line: 1, code: "apiclient.invalid_file", message: "unreadable" })),
          environments: [...environments].map(([file, e]) => ({
            path: `${ROOT}/environments/${file}.yaml`,
            name: file,
            stamp: stamp(e.version),
            environment:
              e.environment &&
              create(ApiEnvironmentSchema, {
                schema: e.environment.schema,
                name: e.environment.name,
                envLabel: e.environment.envLabel,
                color: e.environment.color,
                origins: [...(e.environment.origins ?? [])],
                warnBeforeProdWrites: e.environment.warnBeforeProdWrites,
                variables: (e.environment.variables ?? []).map((v) => ({
                  name: v.name,
                  secret: v.secret,
                  value: v.secret ? FAKE_SECRET_SENTINEL : v.value,
                  secretRef: v.secretRef,
                  secretScope: v.secretScope,
                })),
              }),
          })),
        });
      },
      saveEnvironment: (req) => {
        const env = req.environment;
        record.environmentSaves.push({
          name: req.name,
          label: env?.envLabel ?? "",
          version: req.baseVersion,
          origins: [...(env?.origins ?? [])],
          warn: env?.warnBeforeProdWrites,
          secrets: (env?.variables ?? []).filter((v) => v.secret).map((v) => ({ name: v.name, secretRef: v.secretRef, sentValue: v.value !== "" })),
          plainVariables: (env?.variables ?? []).filter((v) => !v.secret).map((v) => v.name),
        });
        const existing = environments.get(req.name);
        if (existing && req.baseVersion !== `v${existing.version}`) throw hostError(Code.Aborted, "apiclient.conflict");
        if (!existing && req.baseVersion !== "") throw hostError(Code.NotFound, "apiclient.not_found");
        if ((env?.variables ?? []).some((v) => v.secret && v.value !== "")) throw hostError(Code.InvalidArgument, "apiclient.contains_secret");
        const stored = { environment: env, version: nextVersion() };
        environments.set(req.name, stored);
        return create(SaveEnvironmentResponseSchema, {
          record: { path: `${ROOT}/environments/${req.name}.yaml`, name: req.name, stamp: stamp(stored.version), environment: env },
        });
      },
      deleteEnvironment: (req) => {
        record.environmentDeletes.push(req.name);
        const existing = environments.get(req.name);
        if (!existing) throw hostError(Code.NotFound, "apiclient.not_found");
        if (req.baseVersion !== `v${existing.version}`) throw hostError(Code.Aborted, "apiclient.conflict");
        environments.delete(req.name);
        if (active === req.name) active = "";
        return create(DeleteEnvironmentResponseSchema, {});
      },
      setActiveEnvironment: (req) => {
        record.actives.push(req.environmentName);
        active = req.environmentName;
        return create(SetActiveEnvironmentResponseSchema, {});
      },
      getActiveEnvironment: () => create(GetActiveEnvironmentResponseSchema, { environmentName: active }),
      send: (req, ctx) => sender.send(req, ctx),
      cancel: (req) => sender.cancel(req),
      listSecretBindings: (req) => sender.listBindings(req.environmentName),
      approveSecretBinding: (req) => sender.approve(req),
    });
  });

  return {
    transport,
    record,
    control: {
      failNextList: () => {
        failList = true;
      },
      failNextWrite: () => {
        failWrite = true;
      },
      failNextRead: () => {
        failRead = true;
      },
      failNextEnvironments: () => {
        failEnvironments = true;
      },
      touch: (path) => {
        const stored = requireFile(path);
        stored.version = nextVersion();
      },
      send: sender.control,
    },
    paths: () => [...files.keys()].sort(),
    request: (path) => files.get(path)?.request,
  };
}
