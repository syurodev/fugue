// Reads and writes for database connections and their catalog (fugue.database.v1, FUG-291). Every call is classified
// into a DbFailure and every answer is mapped to a view model, so a view never sees a proto message. A password or key
// password travels as bytes and is zeroed as soon as the call settles; nothing here logs, caches or returns one.
// TestConnection streams its steps to a callback and ends with the result; a failed step is a result, not a failure.

import type { Client } from "@connectrpc/connect";
import {
  type DatabaseService,
  type DbCatalogWarning,
  type DbConnection,
  type DbTestStep,
  DbAuth as ProtoAuth,
  DbEngine as ProtoEngine,
  DbObjectKind as ProtoKind,
  DbSaveMode as ProtoSaveMode,
  DbScopeKind as ProtoScope,
  DbSslMode as ProtoSsl,
  DbStep as ProtoStep,
  DbStepStatus as ProtoStepStatus,
} from "../../gen/fugue/database/v1/database_pb";
import {
  classifyDbError,
  type DbAuthVM,
  type DbConnectionVM,
  DbFailure,
  type DbListVM,
  type DbObjectKindVM,
  type DbObjectListVM,
  type DbParsedUrlVM,
  type DbSaveModeVM,
  type DbSchemaListVM,
  type DbSslModeVM,
  type DbStepName,
  type DbStepVM,
  type DbTestResultVM,
  type DbWarningVM,
} from "./databaseTypes";
import { timestampMs } from "./memoryMappers";

const SSL_FROM: Readonly<Partial<Record<ProtoSsl, DbSslModeVM>>> = {
  [ProtoSsl.DISABLE]: "disable",
  [ProtoSsl.REQUIRE]: "require",
  [ProtoSsl.VERIFY_CA]: "verify_ca",
  [ProtoSsl.VERIFY_FULL]: "verify_full",
};
const SSL_TO: Readonly<Record<DbSslModeVM, ProtoSsl>> = {
  disable: ProtoSsl.DISABLE,
  require: ProtoSsl.REQUIRE,
  verify_ca: ProtoSsl.VERIFY_CA,
  verify_full: ProtoSsl.VERIFY_FULL,
};
const SAVE_FROM: Readonly<Partial<Record<ProtoSaveMode, DbSaveModeVM>>> = {
  [ProtoSaveMode.FOREVER]: "forever",
  [ProtoSaveMode.UNTIL_RESTART]: "until_restart",
  [ProtoSaveMode.NEVER]: "never",
};
const SAVE_TO: Readonly<Record<DbSaveModeVM, ProtoSaveMode>> = {
  forever: ProtoSaveMode.FOREVER,
  until_restart: ProtoSaveMode.UNTIL_RESTART,
  never: ProtoSaveMode.NEVER,
};
const STEP_FROM: Readonly<Partial<Record<ProtoStep, DbStepName>>> = {
  [ProtoStep.TUNNEL]: "tunnel",
  [ProtoStep.TCP]: "tcp",
  [ProtoStep.SSL]: "ssl",
  [ProtoStep.AUTH]: "auth",
  [ProtoStep.DATABASE]: "database",
  [ProtoStep.QUERY]: "query",
};
const KIND_FROM: Readonly<Partial<Record<ProtoKind, DbObjectKindVM>>> = {
  [ProtoKind.TABLE]: "table",
  [ProtoKind.VIEW]: "view",
  [ProtoKind.MATERIALIZED_VIEW]: "materialized_view",
  [ProtoKind.SEQUENCE]: "sequence",
  [ProtoKind.FUNCTION]: "function",
  [ProtoKind.PROCEDURE]: "procedure",
};

export function dbConnectionFromProto(c: DbConnection): DbConnectionVM {
  const auth: DbAuthVM = c.auth === ProtoAuth.NONE ? "none" : "user_password";
  return {
    id: c.id,
    name: c.name,
    engine: c.engine === ProtoEngine.MYSQL ? "mysql" : "postgres",
    host: c.host,
    port: c.port,
    database: c.database,
    user: c.user,
    auth,
    saveMode: SAVE_FROM[c.saveMode] ?? "forever",
    sshConfigId: c.sshConfigId,
    ssl: {
      mode: SSL_FROM[c.ssl?.mode ?? ProtoSsl.UNSPECIFIED] ?? "require",
      caPath: c.ssl?.caPath ?? "",
      certPath: c.ssl?.certPath ?? "",
      keyPath: c.ssl?.keyPath ?? "",
    },
    envLabel: c.envLabel,
    color: c.color,
    comment: c.comment,
    schemaFilter: c.schemaFilter,
    sensitiveColumns: c.sensitiveColumns,
    // Unset means on (the host's own default).
    warnBeforeProdWrites: c.warnBeforeProdWrites ?? true,
    scope: c.scopeKind === ProtoScope.WORKSPACE ? "workspace" : "global",
    workspaceId: c.workspaceId,
    hasPassword: c.hasPassword,
    hasKeyPassword: c.hasKeyPassword,
    prodLike: c.prodLike,
    updatedAtMs: timestampMs(c.updatedAt),
  };
}

/** The connection as a request message. The host owns id-derived fields, so only what the form edits is sent. */
export function dbConnectionToProto(
  c: DbConnectionVM,
): Omit<DbConnection, "$typeName" | "$unknown" | "createdAt" | "updatedAt" | "hasPassword" | "hasKeyPassword" | "prodLike"> {
  return {
    id: c.id,
    name: c.name,
    engine: c.engine === "mysql" ? ProtoEngine.MYSQL : ProtoEngine.POSTGRES,
    host: c.host,
    port: c.port,
    database: c.database,
    user: c.auth === "none" ? "" : c.user,
    auth: c.auth === "none" ? ProtoAuth.NONE : ProtoAuth.USER_PASSWORD,
    saveMode: SAVE_TO[c.saveMode],
    sshConfigId: c.sshConfigId,
    ssl: { $typeName: "fugue.database.v1.DbSsl", mode: SSL_TO[c.ssl.mode], caPath: c.ssl.caPath, certPath: c.ssl.certPath, keyPath: c.ssl.keyPath },
    envLabel: c.envLabel,
    color: c.color,
    comment: c.comment,
    schemaFilter: [...c.schemaFilter],
    sensitiveColumns: [...c.sensitiveColumns],
    warnBeforeProdWrites: c.warnBeforeProdWrites,
    scopeKind: c.scope === "workspace" ? ProtoScope.WORKSPACE : ProtoScope.GLOBAL,
    workspaceId: c.scope === "workspace" ? c.workspaceId : "",
  };
}

export function dbStepFromProto(s: DbTestStep): DbStepVM | null {
  const step = STEP_FROM[s.step];
  if (!step || (s.status !== ProtoStepStatus.OK && s.status !== ProtoStepStatus.FAILED)) return null;
  return { step, status: s.status === ProtoStepStatus.OK ? "ok" : "failed", errorCode: s.errorCode, tunnelErrorCode: s.tunnelErrorCode };
}

const warningsFrom = (list: readonly DbCatalogWarning[]): DbWarningVM[] => list.map((w) => ({ code: w.code, schema: w.schema, object: w.object }));

/** What Save and Test send. The secrets are text here and bytes on the wire; this layer keeps none of them. */
export interface DbSecrets {
  readonly password: string;
  readonly keyPassword: string;
  /** The handle ParseConnectionURL returned for a URL that held a password, or "". */
  readonly pendingId: string;
}

export interface SaveDbInput extends DbSecrets {
  readonly connection: DbConnectionVM;
  readonly clearPassword: boolean;
  readonly clearKeyPassword: boolean;
}

export interface DbActions {
  list(workspaceId: string): Promise<DbListVM>;
  save(input: SaveDbInput): Promise<DbConnectionVM>;
  remove(id: string, workspaceId: string): Promise<void>;
  /** The copy never has a password. */
  duplicate(id: string, workspaceId: string): Promise<DbConnectionVM>;
  /** Sends the URL once. Nothing of it is kept here; the answer carries no password. */
  parseUrl(url: string): Promise<DbParsedUrlVM>;
  /** Runs one test of the connection as the form shows it; `onStep` hears each step as it happens. */
  test(connection: DbConnectionVM, workspaceId: string, secrets: DbSecrets, onStep: (step: DbStepVM) => void, signal?: AbortSignal): Promise<DbTestResultVM>;
  listDatabases(id: string, workspaceId: string): Promise<readonly string[]>;
  /** Hands the password of a save mode "never" connection to its next attempt. */
  providePassword(id: string, workspaceId: string, secrets: { readonly password: string; readonly keyPassword: string }): Promise<void>;
  /** `ignoreFilter` lists every schema the server has, for the form; the tree uses the connection's own filter. */
  listSchemas(id: string, workspaceId: string, database: string, ignoreFilter?: boolean): Promise<DbSchemaListVM>;
  listObjects(id: string, workspaceId: string, database: string, schema: string): Promise<DbObjectListVM>;
  /** Drops the host's cache of the connection (schema empty: of the whole database) so the next read is fresh. */
  refreshSchema(id: string, workspaceId: string, database: string, schema: string): Promise<void>;
}

const encoder = new TextEncoder();

/** Runs `call` with the texts as bytes and zeroes the bytes whatever happens. */
async function withBytes<T>(texts: readonly string[], call: (bytes: Uint8Array<ArrayBuffer>[]) => Promise<T>): Promise<T> {
  const bytes = texts.map((t) => encoder.encode(t));
  try {
    return await call(bytes);
  } catch (error) {
    throw classifyDbError(error);
  } finally {
    for (const b of bytes) b.fill(0);
  }
}

async function plain<T>(call: () => Promise<T>): Promise<T> {
  try {
    return await call();
  } catch (error) {
    throw classifyDbError(error);
  }
}

const ident = (i: { readonly name: string; readonly display: string } | undefined) => ({ name: i?.name ?? "", display: i?.display ?? i?.name ?? "" });

export function createDatabaseActions(client: Client<typeof DatabaseService>): DbActions {
  return {
    list: (workspaceId) =>
      plain(async () => {
        const res = await client.listConnections({ workspaceId });
        return { connections: res.connections.map(dbConnectionFromProto), detailsWithheld: res.detailsWithheld };
      }),
    save: (input) =>
      withBytes([input.password, input.keyPassword], async ([password, keyPassword]) => {
        const res = await client.saveConnection({
          connection: dbConnectionToProto(input.connection),
          password,
          keyPassword,
          clearPassword: input.clearPassword,
          clearKeyPassword: input.clearKeyPassword,
          pendingId: input.pendingId,
        });
        if (!res.connection) throw new DbFailure("failed");
        return dbConnectionFromProto(res.connection);
      }),
    remove: (id, workspaceId) =>
      plain(async () => {
        await client.deleteConnection({ id, workspaceId });
      }),
    duplicate: (id, workspaceId) =>
      plain(async () => {
        const res = await client.duplicateConnection({ id, workspaceId });
        if (!res.connection) throw new DbFailure("failed");
        return dbConnectionFromProto(res.connection);
      }),
    parseUrl: (url) =>
      plain(async () => {
        const res = await client.parseConnectionURL({ url });
        const c = res.connection;
        if (!c) throw new DbFailure("invalid_url");
        return {
          engine: c.engine === ProtoEngine.MYSQL ? "mysql" : "postgres",
          host: c.host,
          port: c.port,
          database: c.database,
          user: c.user,
          sslMode: SSL_FROM[c.ssl?.mode ?? ProtoSsl.UNSPECIFIED] ?? "",
          passwordPresent: res.passwordPresent,
          pendingId: res.pendingId,
        };
      }),
    test: (connection, workspaceId, secrets, onStep, signal) =>
      withBytes([secrets.password, secrets.keyPassword], async ([password, keyPassword]) => {
        let result: DbTestResultVM | null = null;
        const request = { connection: dbConnectionToProto(connection), workspaceId, password, keyPassword, pendingId: secrets.pendingId };
        for await (const event of client.testConnection(request, signal ? { signal } : undefined)) {
          if (event.event.case === "step") {
            const step = dbStepFromProto(event.event.value);
            if (step) onStep(step);
          } else if (event.event.case === "result") {
            const r = event.event.value;
            result = { ok: r.ok, failed: r.failed ? dbStepFromProto(r.failed) : null, serverVersion: r.serverVersion, serverMessage: r.serverMessage };
          }
        }
        // A stream that ended without its result died on the way: that is a failed call, not a passed test.
        if (!result) throw new DbFailure("failed");
        return result;
      }),
    listDatabases: (id, workspaceId) => plain(async () => (await client.listDatabases({ id, workspaceId })).databases),
    providePassword: (id, workspaceId, secrets) =>
      withBytes([secrets.password, secrets.keyPassword], async ([password, keyPassword]) => {
        await client.providePassword({ id, workspaceId, password, keyPassword });
      }),
    listSchemas: (id, workspaceId, database, ignoreFilter = false) =>
      plain(async () => {
        const res = await client.listSchemas({ id, workspaceId, database, ignoreFilter });
        return {
          schemas: res.schemas.map((s) => ({ name: ident(s.name), comment: s.comment, accessible: s.accessible })),
          warnings: warningsFrom(res.warnings),
          databaseName: res.databaseName,
        };
      }),
    listObjects: (id, workspaceId, database, schema) =>
      plain(async () => {
        const res = await client.listObjects({ id, workspaceId, database, schema });
        const objects = res.objects.flatMap((o) => {
          const kind = KIND_FROM[o.kind];
          return kind ? [{ name: ident(o.name), kind }] : [];
        });
        return { objects, warnings: warningsFrom(res.warnings) };
      }),
    refreshSchema: (id, workspaceId, database, schema) =>
      plain(async () => {
        await client.refreshSchema({ id, workspaceId, database, schema });
      }),
  };
}
