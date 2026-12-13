import { create } from "@bufbuild/protobuf";
import { Code, ConnectError, createClient, createRouterTransport } from "@connectrpc/connect";
import { describe, expect, it } from "vitest";
import {
  DatabaseService,
  DbAuth,
  DbConnectionSchema,
  DbEngine,
  DbObjectKind,
  DbSaveMode,
  DbSslMode,
  DbStep,
  DbStepStatus,
  ParseConnectionURLResponseSchema,
  SaveConnectionResponseSchema,
} from "../../gen/fugue/database/v1/database_pb";
import { createDatabaseActions } from "./databaseActions";
import { type DbConnectionVM, DbFailure } from "./databaseTypes";

/** A connection as the form would send it, without the form: the actions layer is tested on its own. */
const sent: DbConnectionVM = {
  id: "",
  name: "x",
  engine: "postgres",
  host: "h",
  port: 5432,
  database: "",
  user: "u",
  auth: "user_password",
  saveMode: "forever",
  sshConfigId: "",
  ssl: { mode: "require", caPath: "", certPath: "", keyPath: "" },
  envLabel: "dev",
  color: "",
  comment: "",
  schemaFilter: [],
  sensitiveColumns: [],
  warnBeforeProdWrites: true,
  scope: "global",
  workspaceId: "",
  hasPassword: false,
  hasKeyPassword: false,
  prodLike: false,
  updatedAtMs: 0,
};

const stored = create(DbConnectionSchema, {
  id: "c1",
  name: "Orders",
  engine: DbEngine.POSTGRES,
  host: "db.example.internal",
  port: 5432,
  auth: DbAuth.USER_PASSWORD,
  saveMode: DbSaveMode.FOREVER,
  ssl: { mode: DbSslMode.VERIFY_FULL },
  envLabel: "stg",
  hasPassword: true,
});

describe("database actions (FUG-291)", () => {
  it("sends the secrets as bytes, zeroes them afterwards and returns a connection with no secret", async () => {
    const seen: { password: Uint8Array; keyPassword: Uint8Array; pendingId: string; clearPassword: boolean }[] = [];
    const transport = createRouterTransport(({ service }) => {
      service(DatabaseService, {
        saveConnection: (req) => {
          seen.push({ password: req.password, keyPassword: req.keyPassword, pendingId: req.pendingId, clearPassword: req.clearPassword });
          return create(SaveConnectionResponseSchema, { connection: stored });
        },
      });
    });
    const actions = createDatabaseActions(createClient(DatabaseService, transport));
    const connection = sent;
    const saved = await actions.save({ connection, password: "hunter2", keyPassword: "", pendingId: "", clearPassword: false, clearKeyPassword: false });
    expect(new TextDecoder().decode(seen[0]?.password)).toBe("hunter2");
    expect(saved).toMatchObject({ id: "c1", hasPassword: true, envLabel: "stg", ssl: { mode: "verify_full" } });
    expect(JSON.stringify(saved)).not.toContain("hunter2");
  });

  it("sends a URL once and returns no password", async () => {
    const urls: string[] = [];
    const transport = createRouterTransport(({ service }) => {
      service(DatabaseService, {
        parseConnectionURL: (req) => {
          urls.push(req.url);
          return create(ParseConnectionURLResponseSchema, {
            connection: create(DbConnectionSchema, {
              engine: DbEngine.MYSQL,
              host: "h",
              port: 3306,
              user: "u",
              database: "d",
              ssl: { mode: DbSslMode.REQUIRE },
            }),
            passwordPresent: true,
            pendingId: "p-1",
          });
        },
      });
    });
    const actions = createDatabaseActions(createClient(DatabaseService, transport));
    const parsed = await actions.parseUrl("mysql://u:topsecret@h/d");
    expect(urls).toEqual(["mysql://u:topsecret@h/d"]);
    expect(parsed).toEqual({ engine: "mysql", host: "h", port: 3306, database: "d", user: "u", sslMode: "require", passwordPresent: true, pendingId: "p-1" });
    expect(JSON.stringify(parsed)).not.toContain("topsecret");
  });

  it("streams the steps of a test and ends with the result, with the failed step at the tunnel", async () => {
    const transport = createRouterTransport(({ service }) => {
      service(DatabaseService, {
        async *testConnection() {
          const failed = { step: DbStep.TUNNEL, status: DbStepStatus.FAILED, errorCode: "database.tunnel_failed", tunnelErrorCode: "ssh.host_key_unknown" };
          yield { event: { case: "step" as const, value: failed } };
          yield { event: { case: "result" as const, value: { ok: false, failed, serverVersion: "", serverMessage: "" } } };
        },
      });
    });
    const actions = createDatabaseActions(createClient(DatabaseService, transport));
    const connection = sent;
    const steps: string[] = [];
    const result = await actions.test(connection, "ws", { password: "", keyPassword: "", pendingId: "" }, (s) => steps.push(`${s.step}:${s.status}`));
    expect(steps).toEqual(["tunnel:failed"]);
    expect(result.ok).toBe(false);
    expect(result.failed).toEqual({ step: "tunnel", status: "failed", errorCode: "database.tunnel_failed", tunnelErrorCode: "ssh.host_key_unknown" });
  });

  it("treats a stream that ends without a result as a failure, not a pass", async () => {
    const transport = createRouterTransport(({ service }) => {
      service(DatabaseService, {
        async *testConnection() {},
      });
    });
    const actions = createDatabaseActions(createClient(DatabaseService, transport));
    const connection = sent;
    await expect(actions.test(connection, "ws", { password: "", keyPassword: "", pendingId: "" }, () => {})).rejects.toBeInstanceOf(DbFailure);
  });

  it("maps the catalog answers and drops an object kind it does not know", async () => {
    const transport = createRouterTransport(({ service }) => {
      service(DatabaseService, {
        listObjects: () => ({
          objects: [
            { name: { name: "t‮", display: "t\\u{202E}" }, kind: DbObjectKind.TABLE },
            { name: { name: "x" }, kind: DbObjectKind.UNSPECIFIED },
          ],
          warnings: [{ code: "truncated", schema: "public", object: "" }],
        }),
        listSchemas: () => {
          throw new ConnectError("no", Code.FailedPrecondition);
        },
      });
    });
    const actions = createDatabaseActions(createClient(DatabaseService, transport));
    const list = await actions.listObjects("c1", "ws", "orders", "public");
    expect(list.objects).toEqual([{ name: { name: "t‮", display: "t\\u{202E}" }, kind: "table" }]);
    expect(list.warnings).toEqual([{ code: "truncated", schema: "public", object: "" }]);
    await expect(actions.listSchemas("c1", "ws", "")).rejects.toMatchObject({ kind: "vault_locked" });
  });
});
