// The Database section on a stateful in-memory host, for the Playwright specs (`?database-preview=1`, FUG-291). The fake host
// behaves like the real one where the screens depend on it: a failed step of a test is a result of the stream, not an error; a
// URL's password never comes back and is held by handle; the catalog answers partially (a schema without permission, a list cut
// at its cap). It records only lengths of secrets, never a value.
//
// `?scene=empty` starts with no connections. `?scene=agent` starts with an empty slot and listens to the workspace's `ui:` topic: a spec
// pushes a request with `window.__databasePreview.agent(request)` (FUG-307).
// A spec reads what the screens sent from `window.__databasePreviewRecorded`.

import { create, type MessageInitShape } from "@bufbuild/protobuf";
import { timestampFromMs } from "@bufbuild/protobuf/wkt";
import { Code, ConnectError, createRouterTransport } from "@connectrpc/connect";
import { useEffect, useMemo } from "react";
import {
  DatabaseService,
  DbAuth,
  type DbConnection,
  DbConnectionSchema,
  DbEngine,
  DbObjectKind,
  DbSaveMode,
  DbScopeKind,
  DbSslMode,
  DbStep,
  DbStepStatus,
  DeleteConnectionResponseSchema,
  DuplicateConnectionResponseSchema,
  ListConnectionsResponseSchema,
  ListDatabasesResponseSchema,
  ListObjectsResponseSchema,
  ListSchemasResponseSchema,
  ParseConnectionURLResponseSchema,
  ProvidePasswordResponseSchema,
  RefreshSchemaResponseSchema,
  SaveConnectionResponseSchema,
} from "../../gen/fugue/database/v1/database_pb";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import { SubscribeResponseSchema } from "../../gen/fugue/host/v1/event_pb";
import { HostService } from "../../gen/fugue/host/v1/host_pb";
import { HostStatusResponseSchema } from "../../gen/fugue/host/v1/status_pb";
import { ListResponseSchema, SshAuth, SshConfigSchema, SshConfigService, SshSaveMode, SshScopeKind } from "../../gen/fugue/ssh/v1/ssh_pb";
import { ListWorkspacesResponseSchema, WorkspaceService, WorkspaceSummarySchema } from "../../gen/fugue/workspace/v1/workspace_pb";
import { applyThemeMode, type ThemeMode } from "../../kit";
import { AgentAppFrame } from "../agentui/AgentAppFrame";
import { createHostData, HostDataProvider } from "../data";
import { AppFrame } from "../frame/AppFrame";
import type { FrameData } from "../frame/frameData";
import { SAMPLE_SESSIONS, SAMPLE_WORKSPACES } from "../frame/sampleData";
import { connectionColorHex } from "../modules/database/model/databaseLabels";
import { HostConnectionManager } from "../rpc/hostConnection";
import { createUiFeed, type PreviewAgentRequest } from "./agentUiFeed";
import { type ExportPreviewRecord, exportFakeHandlers, fakeDatabaseExportBridge } from "./databaseExportFake";
import { queryServiceHandlers } from "./databaseQueryPreview";

const NOW = Date.UTC(2026, 12 - 1, 13, 9, 30);

export interface DatabasePreviewRecord {
  readonly saves: {
    id: string;
    name: string;
    envLabel: string;
    sslMode: string;
    sshConfigId: string;
    scope: string;
    host: string;
    database: string;
    passwordLength: number;
    pendingId: string;
    clearPassword: boolean;
    schemaFilter: string[];
  }[];
  /** How many URLs were sent to ParseConnectionURL, and their lengths only. */
  readonly parses: { length: number }[];
  readonly tests: { host: string; sshConfigId: string; sslMode: string; passwordLength: number; pendingId: string }[];
  readonly duplicates: string[];
  readonly deletes: string[];
  readonly refreshes: { id: string; database: string; schema: string }[];
  readonly provides: { id: string; passwordLength: number }[];
  readonly catalogReads: string[];
  /** The start kinds the file dialog was opened with, and how often the host refused a held URL password. */
  readonly picks: string[];
  refusedPending: number;
  /** The export (FUG-306): sessions the sheet opened and closed, and the requests the save dialog got. */
  readonly exports: ExportPreviewRecord;
}

function hostError(code: Code, publicCode: string): ConnectError {
  return new ConnectError("preview host refusal", code, undefined, [{ desc: ErrorDetailSchema, value: { code: publicCode } }]);
}

/** The export's and the table workbench's fakes share one session pair: both record it, and the workbench's ids are the ones handed out. */
function databaseHandlers(record: DatabasePreviewRecord) {
  const exports = exportFakeHandlers(record.exports);
  const query = queryServiceHandlers();
  return {
    ...query,
    ...exports,
    openSession: (...args: Parameters<typeof query.openSession>) => {
      exports.openSession(args[0], args[1]);
      return query.openSession(...args);
    },
    closeSession: (...args: Parameters<typeof query.closeSession>) => {
      exports.closeSession(args[0], args[1]);
      return query.closeSession(...args);
    },
  };
}

function themeParam(): ThemeMode {
  return new URLSearchParams(window.location.search).get("theme") === "dark" ? "dark" : "light";
}

type ConnInit = MessageInitShape<typeof DbConnectionSchema> & { id: string; name: string };

const conn = (c: ConnInit): DbConnection =>
  create(DbConnectionSchema, {
    engine: DbEngine.POSTGRES,
    port: 5432,
    auth: DbAuth.USER_PASSWORD,
    user: "app_readonly",
    saveMode: DbSaveMode.FOREVER,
    ssl: { mode: DbSslMode.REQUIRE },
    warnBeforeProdWrites: true,
    scopeKind: DbScopeKind.GLOBAL,
    hasPassword: true,
    createdAt: timestampFromMs(NOW - 86_400_000),
    updatedAt: timestampFromMs(NOW - 3_600_000),
    ...(c as Partial<ConnInit>),
  } as ConnInit);

function seed(): DbConnection[] {
  return [
    conn({
      id: "db-orders",
      name: "Orders (RDS)",
      host: "orders.c9x2.eu-west-1.rds.example.internal",
      database: "orders",
      sshConfigId: "ssh-bastion",
      ssl: { mode: DbSslMode.VERIFY_FULL, caPath: "/home/dev/.postgresql/rds-ca.pem" },
      envLabel: "prod",
      prodLike: true,
      color: connectionColorHex("Red"),
      // The saved filter hides tmp_a and tmp_b: the Schemas tab still offers them, from the unfiltered list.
      schemaFilter: ["public", "audit", "payroll"],
    }),
    conn({
      id: "db-shop",
      name: "Shop",
      engine: DbEngine.MYSQL,
      port: 3306,
      host: "shop.stg.example.internal",
      database: "shop",
      user: "shop",
      envLabel: "stg",
      color: connectionColorHex("Yellow"),
      schemaFilter: ["shop*"],
    }),
    conn({
      id: "db-local",
      name: "Local scratch",
      host: "127.0.0.1",
      database: "scratch",
      user: "dev",
      ssl: { mode: DbSslMode.DISABLE },
      envLabel: "dev",
      color: connectionColorHex("Green"),
      scopeKind: DbScopeKind.WORKSPACE,
      workspaceId: "ws-fugue",
      hasPassword: false,
    }),
  ];
}

const ident = (name: string) => ({ name, display: name });

export function DatabasePreview() {
  const theme = themeParam();
  const scene = new URLSearchParams(window.location.search).get("scene") ?? "list";

  const { hostData, manager } = useMemo(() => {
    let connections =
      scene === "empty"
        ? []
        : scene === "default-db" || scene === "multi-db"
          ? [
              conn({
                id: "db-default",
                name: "Local PostgreSQL",
                host: "127.0.0.1",
                database: "",
                user: "dev",
                envLabel: "dev",
                color: connectionColorHex("Green"),
              }),
            ]
          : seed();
    let sequence = 100;
    const record: DatabasePreviewRecord = {
      saves: [],
      parses: [],
      tests: [],
      duplicates: [],
      deletes: [],
      refreshes: [],
      provides: [],
      catalogReads: [],
      picks: [],
      refusedPending: 0,
      exports: { sessionsOpened: [], sessionsClosed: [], dialogs: [] },
    };
    // What the host holds for a pasted URL, by handle: it refuses the password for another host or port, a tunnel, or a weaker SSL mode.
    const pendings = new Map<string, { host: string; port: number; ssl: DbSslMode }>();
    const ranks: Record<number, number> = { [DbSslMode.DISABLE]: 0, [DbSslMode.REQUIRE]: 1, [DbSslMode.VERIFY_CA]: 2, [DbSslMode.VERIFY_FULL]: 3 };
    const checkPending = (id: string, c: DbConnection | undefined) => {
      if (id === "") return;
      const held = pendings.get(id);
      const weaker = held !== undefined && (ranks[c?.ssl?.mode ?? 0] ?? 0) < (ranks[held.ssl] ?? 0);
      if (!held || !c || c.host !== held.host || c.port !== held.port || c.sshConfigId !== "" || weaker) {
        record.refusedPending += 1;
        throw hostError(Code.InvalidArgument, "database.invalid_connection");
      }
    };
    (window as unknown as { __databasePreviewRecorded?: DatabasePreviewRecord }).__databasePreviewRecorded = record;
    const uiFeed = createUiFeed();
    (window as unknown as { __databasePreview?: { agent(request: PreviewAgentRequest): void } }).__databasePreview = {
      agent: (request) => uiFeed.push("ws-fugue", request),
    };

    const transport = createRouterTransport(({ service }) => {
      service(HostService, {
        hostStatus: () => create(HostStatusResponseSchema, { hostVersion: "preview-1", incarnationId: "inc-preview" }),
        async *subscribe(_req, ctx) {
          yield create(SubscribeResponseSchema, { kind: { case: "snapshot", value: { sequence: 1n, incarnationId: "inc-preview", state: new Uint8Array() } } });
          if (_req.topic.startsWith("ui:")) {
            yield* uiFeed.stream(_req.topic, ctx.signal);
            return;
          }
          await new Promise<void>((resolve) => {
            if (ctx.signal.aborted) resolve();
            else ctx.signal.addEventListener("abort", () => resolve(), { once: true });
          });
        },
      });
      service(DatabaseService, {
        ...databaseHandlers(record),
        listConnections: (req) =>
          create(ListConnectionsResponseSchema, {
            connections: connections.filter((c) => c.scopeKind === DbScopeKind.GLOBAL || c.workspaceId === req.workspaceId),
          }),
        saveConnection: (req) => {
          const input = req.connection;
          if (!input) throw hostError(Code.InvalidArgument, "database.invalid_connection");
          record.saves.push({
            id: input.id,
            name: input.name,
            envLabel: input.envLabel,
            sslMode: DbSslMode[input.ssl?.mode ?? 0] ?? "",
            sshConfigId: input.sshConfigId,
            scope: DbScopeKind[input.scopeKind] ?? "",
            host: input.host,
            database: input.database,
            passwordLength: req.password.byteLength,
            pendingId: req.pendingId,
            clearPassword: req.clearPassword,
            schemaFilter: [...input.schemaFilter],
          });
          if (req.password.byteLength === 0) checkPending(req.pendingId, input);
          if (connections.some((c) => c.name === input.name && c.id !== input.id && c.scopeKind === input.scopeKind))
            throw hostError(Code.AlreadyExists, "database.name_taken");
          const existing = connections.find((c) => c.id === input.id);
          const next = create(DbConnectionSchema, {
            ...input,
            id: existing ? existing.id : `db-${++sequence}`,
            hasPassword: req.password.byteLength > 0 || req.pendingId !== "" || Boolean(existing?.hasPassword && !req.clearPassword),
            prodLike: !["dev", "uat", "stg"].includes(input.envLabel),
            updatedAt: timestampFromMs(NOW),
          });
          connections = existing ? connections.map((c) => (c.id === next.id ? next : c)) : [...connections, next];
          return create(SaveConnectionResponseSchema, { connection: next });
        },
        deleteConnection: (req) => {
          record.deletes.push(req.id);
          connections = connections.filter((c) => c.id !== req.id);
          return create(DeleteConnectionResponseSchema, {});
        },
        duplicateConnection: (req) => {
          record.duplicates.push(req.id);
          const original = connections.find((c) => c.id === req.id);
          if (!original) throw hostError(Code.NotFound, "database.not_found");
          // The copy never has a password.
          const copy = create(DbConnectionSchema, {
            ...original,
            id: `db-${++sequence}`,
            name: `${original.name} (copy)`,
            hasPassword: false,
            hasKeyPassword: false,
          });
          connections = [...connections, copy];
          return create(DuplicateConnectionResponseSchema, { connection: copy });
        },
        parseConnectionURL: (req) => {
          record.parses.push({ length: req.url.length });
          let u: URL;
          try {
            u = new URL(req.url.trim().replace(/^jdbc:/, ""));
          } catch {
            throw hostError(Code.InvalidArgument, "database.invalid_url");
          }
          const mysql = u.protocol.startsWith("mysql");
          const mode = u.searchParams.get("sslmode") ?? "";
          const ssl =
            (
              { disable: DbSslMode.DISABLE, require: DbSslMode.REQUIRE, "verify-ca": DbSslMode.VERIFY_CA, "verify-full": DbSslMode.VERIFY_FULL } as Record<
                string,
                DbSslMode
              >
            )[mode] ?? DbSslMode.UNSPECIFIED;
          const pending = u.password !== "" ? `pending-preview-${pendings.size + 1}` : "";
          if (pending)
            pendings.set(pending, { host: u.hostname, port: u.port === "" ? 0 : Number(u.port), ssl: ssl === DbSslMode.UNSPECIFIED ? DbSslMode.REQUIRE : ssl });
          return create(ParseConnectionURLResponseSchema, {
            connection: create(DbConnectionSchema, {
              engine: mysql ? DbEngine.MYSQL : DbEngine.POSTGRES,
              host: u.hostname,
              port: u.port === "" ? 0 : Number(u.port),
              database: u.pathname.replace(/^\//, ""),
              user: decodeURIComponent(u.username),
              ssl: { mode: ssl },
            }),
            passwordPresent: u.password !== "",
            pendingId: pending,
          });
        },
        async *testConnection(req) {
          const c = req.connection;
          if (req.password.byteLength === 0) checkPending(req.pendingId, c);
          record.tests.push({
            host: c?.host ?? "",
            sshConfigId: c?.sshConfigId ?? "",
            sslMode: DbSslMode[c?.ssl?.mode ?? 0] ?? "",
            passwordLength: req.password.byteLength,
            pendingId: req.pendingId,
          });
          const ok = (step: DbStep) => ({ event: { case: "step" as const, value: { step, status: DbStepStatus.OK, errorCode: "", tunnelErrorCode: "" } } });
          const viaTunnel = (c?.sshConfigId ?? "") !== "";
          if (viaTunnel) {
            if (c?.sshConfigId === "ssh-unknown") {
              const failed = { step: DbStep.TUNNEL, status: DbStepStatus.FAILED, errorCode: "database.tunnel_failed", tunnelErrorCode: "ssh.host_key_unknown" };
              yield { event: { case: "step" as const, value: failed } };
              yield { event: { case: "result" as const, value: { ok: false, failed, serverVersion: "", serverMessage: "" } } };
              return;
            }
            yield ok(DbStep.TUNNEL);
          }
          yield ok(DbStep.TCP);
          if (c?.ssl?.mode !== DbSslMode.DISABLE) yield ok(DbStep.SSL);
          yield ok(DbStep.AUTH);
          yield ok(DbStep.DATABASE);
          yield ok(DbStep.QUERY);
          yield {
            event: {
              case: "result" as const,
              value: {
                ok: true,
                serverVersion: c?.engine === DbEngine.MYSQL ? "8.4.3" : "PostgreSQL 17.2 (Debian 17.2-1.pgdg120+1) on x86_64-pc-linux-gnu",
                serverMessage: "",
              },
            },
          };
        },
        listDatabases: (req) => {
          // The default-db scene is a server whose database list cannot be read, so the tree falls back to one default node.
          if (scene === "default-db") throw hostError(Code.Unavailable, "database.unreachable");
          // The real host lists by name; the multi-db scene is a connection with no database.
          return create(ListDatabasesResponseSchema, {
            databases:
              req.id === "db-default"
                ? ["analytics", "dev_playground", "postgres", "reporting", "staging"]
                : ["orders", "orders_test", "postgres", "reporting"],
          });
        },
        providePassword: (req) => {
          record.provides.push({ id: req.id, passwordLength: req.password.byteLength });
          return create(ProvidePasswordResponseSchema, {});
        },
        listSchemas: (req) => {
          record.catalogReads.push(`schemas:${req.id}:${req.database}${req.ignoreFilter ? ":all" : ""}`);
          const conn = connections.find((c) => c.id === req.id);
          const globs = (conn?.schemaFilter ?? []).map(
            (e) =>
              new RegExp(
                `^${e
                  .split("*")
                  .map((part) => part.replace(/[.+?^${}()|[\]\\]/g, "\\$&"))
                  .join(".*")}$`,
              ),
          );
          // The host lists what the connection's schema filter allows, unless the caller asks for everything.
          const allowed = (name: string) => req.ignoreFilter || globs.length === 0 || globs.some((g) => g.test(name));
          const perDatabase: Record<string, string[]> = {
            analytics: ["public", "events"],
            postgres: ["public"],
            reporting: ["public", "marts"],
            staging: ["public", "audit"],
          };
          const names =
            req.id === "db-shop"
              ? ["shop", "shop_archive", "analytics"]
              : ((scene === "multi-db" ? perDatabase[req.database] : undefined) ?? ["public", "audit", "payroll", "tmp_a", "tmp_b"]);
          const schemas = names.filter(allowed).map((n) => ({ name: ident(n), accessible: n !== "payroll" }));
          return create(ListSchemasResponseSchema, {
            databaseName: req.id === "db-default" ? "dev_playground" : "",
            schemas,
            warnings: schemas.some((x) => x.name.name === "payroll") ? [{ code: "permission_denied", schema: "payroll", object: "" }] : [],
          });
        },
        listObjects: (req) => {
          record.catalogReads.push(`objects:${req.id}:${req.database}:${req.schema}`);
          if (req.schema === "audit") {
            return create(ListObjectsResponseSchema, {
              objects: [
                { name: ident("events_2026_01"), kind: DbObjectKind.TABLE },
                { name: ident("events_2026_02"), kind: DbObjectKind.TABLE },
              ],
              warnings: [{ code: "truncated", schema: "audit", object: "" }],
            });
          }
          return create(ListObjectsResponseSchema, {
            objects: [
              { name: ident("customers"), kind: DbObjectKind.TABLE },
              { name: ident("orders"), kind: DbObjectKind.TABLE },
              { name: ident("order_items"), kind: DbObjectKind.TABLE },
              { name: ident("order_totals"), kind: DbObjectKind.VIEW },
              { name: ident("orders_id_seq"), kind: DbObjectKind.SEQUENCE },
              { name: { name: "evil‮table", display: "evil\\u{202E}table" }, kind: DbObjectKind.TABLE },
            ],
            warnings: [{ code: "permission_denied", schema: "public", object: "customers" }],
          });
        },
        refreshSchema: (req) => {
          record.refreshes.push({ id: req.id, database: req.database, schema: req.schema });
          return create(RefreshSchemaResponseSchema, {});
        },
      });
      service(SshConfigService, {
        list: () => {
          const cfg = (id: string, name: string, host: string, scope = SshScopeKind.GLOBAL, workspaceId = "") =>
            create(SshConfigSchema, {
              id,
              name,
              host,
              port: 22,
              user: "deploy",
              auth: SshAuth.KEY_FILE,
              saveMode: SshSaveMode.FOREVER,
              scopeKind: scope,
              workspaceId,
            });
          return create(ListResponseSchema, {
            configs: [
              cfg("ssh-bastion", "Staging bastion", "bastion.example.internal"),
              cfg("ssh-unknown", "New bastion", "new-bastion.example.internal"),
              cfg("ssh-ws", "Fugue CI runner", "ci.example.internal", SshScopeKind.WORKSPACE, "ws-fugue"),
            ],
          });
        },
      });
      service(WorkspaceService, {
        listWorkspaces: () =>
          create(ListWorkspacesResponseSchema, { workspaces: SAMPLE_WORKSPACES.map((x) => create(WorkspaceSummarySchema, { id: x.id, name: x.name })) }),
      });
    });

    const mgr = new HostConnectionManager({ transport });
    return { hostData: createHostData({ transport, manager: mgr, agentUiClaim: async () => true }), manager: mgr };
  }, [scene]);

  useEffect(() => {
    manager.start();
    return () => {
      void manager.stop();
    };
  }, [manager]);

  useEffect(() => applyThemeMode(theme), [theme]);

  // The file dialog of the real app: it answers with a fixed path and records where it was asked to start. A spec may install its own first.
  useEffect(() => {
    const g = globalThis as unknown as { fugue?: { pickKeyFile?: (start?: string) => Promise<string | null>; databaseExport?: unknown } };
    if (g.fugue?.pickKeyFile) return;
    g.fugue = {
      ...g.fugue,
      databaseExport: fakeDatabaseExportBridge((window as unknown as { __databasePreviewRecorded: DatabasePreviewRecord }).__databasePreviewRecorded.exports),
      pickKeyFile: async (start) => {
        (window as unknown as { __databasePreviewRecorded?: DatabasePreviewRecord }).__databasePreviewRecorded?.picks.push(start ?? "");
        return start === "home" ? "/home/dev/certs/server-ca.pem" : "/home/dev/.ssh/id_ed25519";
      },
    };
  }, []);

  const frameData = useMemo<FrameData>(() => {
    const pane = { kind: "database" as const, title: "Database", workspaceId: "ws-fugue" };
    // The agent scene starts with nothing but an empty slot: the screen is opened by a request.
    const start = scene === "agent" ? { kind: "empty" as const, title: "Empty slot" } : pane;
    return { workspaces: SAMPLE_WORKSPACES, sessions: SAMPLE_SESSIONS, initialPanes: [start], fillPanes: [pane] };
  }, [scene]);

  return (
    <HostDataProvider data={hostData}>
      {scene === "agent" ? (
        <AgentAppFrame initialTheme={theme} platformOverride="linux" initialPreset="1-up" data={frameData} />
      ) : (
        <AppFrame initialTheme={theme} platformOverride="linux" initialPreset="1-up" data={frameData} requestedSection={{ section: "database", nonce: 1 }} />
      )}
    </HostDataProvider>
  );
}
