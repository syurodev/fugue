import { describe, expect, it } from "vitest";
import { type DbConnectionVM, type DbDatabaseListVM, DbFailure, type DbObjectKindVM, type DbObjectListVM, type DbSchemaListVM } from "../../../data";
import {
  ariaPositions,
  buildRows,
  type CatalogData,
  connKey,
  type DbGroup,
  databaseKey,
  databaseRequests,
  databasesKey,
  folderKey,
  groupConnections,
  type LoadState,
  objectListKey,
  objectRequests,
  rememberDefaultNames,
  requestsFor,
  schemaKey,
  schemaListKey,
} from "./databaseTree";

const conn = (patch: Partial<DbConnectionVM>): DbConnectionVM => ({
  id: "pg",
  name: "Orders",
  engine: "postgres",
  host: "db.example.internal",
  port: 5432,
  database: "orders",
  user: "app",
  auth: "user_password",
  saveMode: "forever",
  sshConfigId: "",
  ssl: { mode: "require", caPath: "", certPath: "", keyPath: "" },
  envLabel: "prod",
  color: "",
  comment: "",
  schemaFilter: [],
  sensitiveColumns: [],
  warnBeforeProdWrites: true,
  scope: "global",
  workspaceId: "",
  hasPassword: true,
  hasKeyPassword: false,
  prodLike: true,
  updatedAtMs: 0,
  ...patch,
});
const pg = conn({});
const my = conn({ id: "my", name: "Shop", engine: "mysql", port: 3306, database: "" });
const groups: DbGroup[] = [{ scope: "global", label: "Global", connections: [pg, my] }];

const ident = (name: string, display = name) => ({ name, display });
const schemas = (names: string[], warnings: DbSchemaListVM["warnings"] = [], databaseName = ""): DbSchemaListVM => ({
  schemas: names.map((n) => ({ name: ident(n), comment: "", accessible: !n.startsWith("locked") })),
  warnings,
  databaseName,
});
const objects = (items: [string, DbObjectKindVM][], warnings: DbObjectListVM["warnings"] = []): DbObjectListVM => ({
  objects: items.map(([n, kind]) => ({ name: ident(n), kind })),
  warnings,
});
const databaseList = (databases: string[]): DbDatabaseListVM => ({ databases });
const ready = (data: CatalogData): LoadState<CatalogData> => ({ status: "ready", data });
const rows = (expanded: string[], loads: [string, LoadState<CatalogData>][], withheld = false) =>
  buildRows({ groups, expanded: new Set(expanded), loads: new Map(loads), withheld });
const kinds = (r: ReturnType<typeof buildRows>) => r.map((x) => `${x.depth}:${x.kind}${"status" in x ? `:${x.status}` : ""}`);

describe("lazy tree loading (FUG-291)", () => {
  it("reads nothing while every node is closed", () => {
    expect(requestsFor(groups, new Set(), false)).toEqual([]);
    expect(rows([], []).map((r) => r.kind)).toEqual(["group", "connection", "connection"]);
  });

  it("reads one level at a time: a connection's schemas only once it is open, objects only once a schema is", () => {
    const open = new Set([connKey("my")]);
    expect(requestsFor(groups, open, false).map((r) => r.key)).toEqual([schemaListKey("my", "")]);
    // PostgreSQL has a database level first: nothing is read until the database is open.
    expect(requestsFor(groups, new Set([connKey("pg")]), false)).toEqual([]);
    const withDb = new Set([connKey("pg"), databaseKey("pg", "orders")]);
    expect(requestsFor(groups, withDb, false).map((r) => ({ kind: r.kind, database: "database" in r ? r.database : "" }))).toEqual([
      { kind: "schemas", database: "orders" },
    ]);

    const loads = new Map([[schemaListKey("pg", "orders"), ready(schemas(["public", "audit"]))]]);
    expect(objectRequests(groups, withDb, loads)).toEqual([]);
    const withSchema = new Set([...withDb, schemaKey("pg", "orders", "public")]);
    expect(objectRequests(groups, withSchema, loads).map((r) => (r.kind === "objects" ? r.schema : ""))).toEqual(["public"]);
  });

  it("reads nothing while the vault is locked", () => {
    expect(requestsFor(groups, new Set([connKey("my")]), true)).toEqual([]);
    const r = rows([connKey("my")], [], true);
    expect(r.find((x) => x.kind === "connection" && x.conn.id === "my")).toMatchObject({ expandable: false, expanded: false });
  });

  it("shows a loading row, then the schemas, then the objects grouped by kind", () => {
    const open = [connKey("pg"), databaseKey("pg", "orders")];
    expect(kinds(rows(open, []))).toContain("2:status:loading");

    const sKey = schemaKey("pg", "orders", "public");
    const loads: [string, LoadState<CatalogData>][] = [
      [schemaListKey("pg", "orders"), ready(schemas(["public", "locked_vault"]))],
      [
        objectListKey("pg", "orders", "public"),
        ready(
          objects([
            ["orders", "table"],
            ["customers", "table"],
            ["order_totals", "view"],
            ["seq_1", "sequence"],
          ]),
        ),
      ],
    ];
    const shut = rows([...open, sKey], loads);
    expect(kinds(shut)).toEqual(["0:group", "0:connection", "1:database", "2:schema", "3:folder", "3:folder", "3:folder", "2:schema", "0:connection"]);
    const folders = shut.filter((r) => r.kind === "folder");
    expect(folders.map((f) => (f.kind === "folder" ? [f.folder, f.count, f.expanded] : []))).toEqual([
      ["table", 2, false],
      ["view", 1, false],
      ["sequence", 1, false],
    ]);

    const full = rows([...open, sKey, folderKey(sKey, "table")], loads);
    expect(full.filter((r) => r.kind === "object").map((r) => (r.kind === "object" ? r.object.name.name : ""))).toEqual(["orders", "customers"]);
  });

  it("does not open a schema the role cannot use", () => {
    const sKey = schemaKey("pg", "orders", "locked_vault");
    const loads: [string, LoadState<CatalogData>][] = [[schemaListKey("pg", "orders"), ready(schemas(["locked_vault"]))]];
    const r = rows([connKey("pg"), databaseKey("pg", "orders"), sKey], loads);
    expect(r.find((x) => x.kind === "schema")).toMatchObject({ expanded: false });
    expect(objectRequests(groups, new Set([connKey("pg"), databaseKey("pg", "orders"), sKey]), new Map(loads))).toEqual([]);
  });

  it("lists a MySQL connection's schemas directly under it", () => {
    const loads: [string, LoadState<CatalogData>][] = [[schemaListKey("my", ""), ready(schemas(["shop", "mysql"]))]];
    expect(kinds(rows([connKey("my")], loads)).slice(-3)).toEqual(["0:connection", "1:schema", "1:schema"]);
  });

  it('falls back to one database row read with database "" when the database list fails (FUG-315, FUG-316)', () => {
    const bare: DbGroup[] = [{ scope: "global", label: "Global", connections: [conn({ database: "" })] }];
    const dKey = databaseKey("pg", "");
    const failed: [string, LoadState<CatalogData>][] = [[databasesKey("pg"), { status: "error", failure: new DbFailure("unreachable") }]];
    const closed = buildRows({ groups: bare, expanded: new Set([connKey("pg")]), loads: new Map(failed), withheld: false });
    expect(closed.at(-1)).toMatchObject({ kind: "database", database: "", label: "Default database", expanded: false });
    const open = new Set([connKey("pg"), dKey]);
    expect(requestsFor(bare, open, false).map((r) => r.kind)).toEqual(["databases", "schemas"]);
    // The default node is read with the connection's first phase, so the database level asks for nothing more.
    expect(databaseRequests(bare, open, new Map(failed))).toEqual([]);
    const loads = new Map([...failed, [schemaListKey("pg", ""), ready(schemas(["public"], [], "orders_prod"))]]);
    const named = buildRows({ groups: bare, expanded: open, loads, withheld: false });
    expect(named.map((r) => r.kind)).toEqual(["group", "connection", "database", "schema"]);
    expect(named[2]).toMatchObject({ label: "orders_prod" });
    const sKey = schemaKey("pg", "", "public");
    expect(objectRequests(bare, new Set([...open, sKey]), loads).map((r) => ("database" in r ? r.database : ""))).toEqual([""]);
  });

  it("falls back to the default row when the list shows no database", () => {
    const bare: DbGroup[] = [{ scope: "global", label: "Global", connections: [conn({ database: "" })] }];
    const loads = new Map([[databasesKey("pg"), ready(databaseList([]))]]);
    const r = buildRows({ groups: bare, expanded: new Set([connKey("pg")]), loads, withheld: false });
    expect(r.filter((x) => x.kind === "database")).toMatchObject([{ database: "" }]);
  });

  it("keeps the reported name while the node is closed, and drops it when the connection is edited", () => {
    const bare: DbGroup[] = [{ scope: "global", label: "Global", connections: [conn({ database: "" })] }];
    const open = new Map([[schemaListKey("pg", ""), ready(schemas(["public"], [], "orders_prod"))]]);
    const remembered = rememberDefaultNames(new Map(), bare, open);
    const labelWith = (names: Map<string, { rev: number; name: string }>) =>
      buildRows({
        groups: bare,
        expanded: new Set([connKey("pg")]),
        loads: new Map([[databasesKey("pg"), { status: "error" as const, failure: new DbFailure("unreachable") }]]),
        withheld: false,
        defaultNames: new Map([...names].map(([id, v]) => [id, v.name])),
      })[2];
    // Collapsed: no load, the remembered name stays.
    const collapsed = rememberDefaultNames(remembered, bare, new Map());
    expect(labelWith(collapsed)).toMatchObject({ kind: "database", label: "orders_prod" });
    // Edited: the connection's update time changed, so the name is dropped.
    const edited: DbGroup[] = [{ scope: "global", label: "Global", connections: [conn({ database: "", updatedAtMs: 5 })] }];
    expect(rememberDefaultNames(collapsed, edited, new Map()).size).toBe(0);
  });

  it("keeps the default label when the server did not report a name", () => {
    const bare: DbGroup[] = [{ scope: "global", label: "Global", connections: [conn({ database: "" })] }];
    const loads = new Map<string, LoadState<CatalogData>>([
      [databasesKey("pg"), ready(databaseList([]))],
      [schemaListKey("pg", ""), ready(schemas(["public"]))],
    ]);
    const r = buildRows({ groups: bare, expanded: new Set([connKey("pg"), databaseKey("pg", "")]), loads, withheld: false });
    expect(r[2]).toMatchObject({ kind: "database", label: "Default database" });
  });
});

describe("partial results and failures (FUG-291)", () => {
  const open = [connKey("pg"), databaseKey("pg", "orders")];

  it("puts a permission warning on the schema it names and keeps the rest of the tree", () => {
    const loads: [string, LoadState<CatalogData>][] = [
      [schemaListKey("pg", "orders"), ready(schemas(["public", "payroll"], [{ code: "permission_denied", schema: "payroll", object: "" }]))],
    ];
    const r = rows(open, loads);
    const byName = Object.fromEntries(r.flatMap((x) => (x.kind === "schema" ? [[x.schema.name.name, x.warnings]] : [])));
    expect(byName.public).toEqual([]);
    expect(byName.payroll).toEqual([{ code: "permission_denied", schema: "payroll", object: "" }]);
  });

  it("puts a warning on the object it names", () => {
    const sKey = schemaKey("pg", "orders", "public");
    const loads: [string, LoadState<CatalogData>][] = [
      [schemaListKey("pg", "orders"), ready(schemas(["public"]))],
      [
        objectListKey("pg", "orders", "public"),
        ready(
          objects(
            [
              ["secret_t", "table"],
              ["open_t", "table"],
            ],
            [{ code: "permission_denied", schema: "public", object: "secret_t" }],
          ),
        ),
      ],
    ];
    const r = rows([...open, sKey, folderKey(sKey, "table")], loads);
    const objs = r.filter((x) => x.kind === "object");
    expect(objs.map((o) => (o.kind === "object" ? o.warnings.length : -1))).toEqual([1, 0]);
  });

  it("shows a 'more not shown' row for a truncated object list, and a note for a list it could not complete", () => {
    const sKey = schemaKey("pg", "orders", "public");
    const loads: [string, LoadState<CatalogData>][] = [
      [schemaListKey("pg", "orders"), ready(schemas(["public"]))],
      [
        objectListKey("pg", "orders", "public"),
        ready(
          objects(
            [["t", "table"]],
            [
              { code: "truncated", schema: "public", object: "" },
              { code: "not_visible", schema: "public", object: "" },
            ],
          ),
        ),
      ],
    ];
    const r = rows([...open, sKey], loads);
    const status = r.filter((x) => x.kind === "status");
    expect(status.map((s) => (s.kind === "status" ? [s.status, s.text] : []))).toEqual([
      ["more", "More not shown"],
      ["note", "Some entries are not visible to this user."],
    ]);
  });

  it("shows a 'more not shown' row for a truncated schema list", () => {
    const loads: [string, LoadState<CatalogData>][] = [[schemaListKey("pg", "orders"), ready(schemas(["a"], [{ code: "truncated", schema: "", object: "" }]))]];
    expect(rows(open, loads).at(-2)).toMatchObject({ kind: "status", status: "more" });
  });

  it("fails one node and not the tree", () => {
    const sKey = schemaKey("pg", "orders", "public");
    const failure = new DbFailure("auth_failed");
    const loads: [string, LoadState<CatalogData>][] = [
      [schemaListKey("pg", "orders"), ready(schemas(["public", "other"]))],
      [objectListKey("pg", "orders", "public"), { status: "error", failure }],
    ];
    const r = rows([...open, sKey], loads);
    expect(r.filter((x) => x.kind === "schema")).toHaveLength(2);
    expect(r.find((x) => x.kind === "status")).toMatchObject({ status: "error", failure, retryKey: objectListKey("pg", "orders", "public") });
    expect(r.at(-1)).toMatchObject({ kind: "connection", conn: { id: "my" } });
  });

  it("shows an empty list as a row, not as nothing", () => {
    const loads: [string, LoadState<CatalogData>][] = [[schemaListKey("my", ""), ready(schemas([]))]];
    expect(rows([connKey("my")], loads).at(-1)).toMatchObject({ kind: "status", status: "empty" });
  });
});

describe("grouping (FUG-291)", () => {
  it("splits by scope, sorts by name and leaves an empty scope out", () => {
    const list = [conn({ id: "b", name: "Beta" }), conn({ id: "a", name: "alpha" }), conn({ id: "w", name: "Zed", scope: "workspace", workspaceId: "ws" })];
    const g = groupConnections(list, "Fugue");
    expect(g.map((x) => [x.label, x.connections.map((c) => c.name)])).toEqual([
      ["Global", ["alpha", "Beta"]],
      ["Workspace · Fugue", ["Zed"]],
    ]);
    expect(groupConnections([list[0] as DbConnectionVM], "Fugue").map((x) => x.scope)).toEqual(["global"]);
  });
});

describe("tree positions (FUG-291)", () => {
  it("counts the siblings of each item, so a virtualized tree still announces '2 of 3'", () => {
    const sKey = schemaKey("pg", "orders", "public");
    const loads: [string, LoadState<CatalogData>][] = [
      [schemaListKey("pg", "orders"), ready(schemas(["public", "audit"]))],
      [
        objectListKey("pg", "orders", "public"),
        ready(
          objects([
            ["t", "table"],
            ["v", "view"],
          ]),
        ),
      ],
    ];
    const r = rows([connKey("pg"), databaseKey("pg", "orders"), sKey], loads);
    const at = ariaPositions(r);
    expect(at.get(connKey("pg"))).toEqual({ pos: 1, size: 2 });
    expect(at.get(connKey("my"))).toEqual({ pos: 2, size: 2 });
    expect(at.get(schemaKey("pg", "orders", "audit"))).toEqual({ pos: 2, size: 2 });
    expect(at.get(folderKey(sKey, "view"))).toEqual({ pos: 2, size: 2 });
  });
});

describe("one pool per database of a connection with no database (FUG-316)", () => {
  const bare: DbGroup[] = [{ scope: "global", label: "Global", connections: [conn({ database: "" })] }];
  const listed = new Map<string, LoadState<CatalogData>>([[databasesKey("pg"), ready(databaseList(["reporting", "orders", "Postgres"]))]]);
  const build = (expanded: string[], loads: Map<string, LoadState<CatalogData>>) =>
    buildRows({ groups: bare, expanded: new Set(expanded), loads, withheld: false });
  const databaseRows = (r: ReturnType<typeof buildRows>) => r.flatMap((x) => (x.kind === "database" ? [x.database] : []));

  it("asks for the database list once the connection is open and shows a loading row until it arrives", () => {
    expect(requestsFor(bare, new Set(), false)).toEqual([]);
    // The own database is read too: its name tells which node the connection's own pool serves.
    expect(requestsFor(bare, new Set([connKey("pg")]), false)).toMatchObject([
      { key: databasesKey("pg"), kind: "databases" },
      { key: schemaListKey("pg", ""), kind: "schemas", database: "" },
    ]);
    expect(kinds(build([connKey("pg")], new Map()))).toEqual(["0:group", "0:connection", "1:status:loading"]);
  });

  it("lists every database sorted by name, each closed until it is opened", () => {
    const r = build([connKey("pg")], listed);
    expect(databaseRows(r)).toEqual(["orders", "Postgres", "reporting"]);
    expect(r.filter((x) => x.kind === "database").map((x) => (x.kind === "database" ? x.label : ""))).toEqual(["orders", "Postgres", "reporting"]);
    expect(databaseRequests(bare, new Set([connKey("pg")]), listed)).toEqual([]);
  });

  it("reads the schemas and objects of each open database on its own, by that database's name", () => {
    const open = new Set([connKey("pg"), databaseKey("pg", "orders"), databaseKey("pg", "reporting")]);
    expect(databaseRequests(bare, open, listed).map((r) => (r.kind === "schemas" ? r.database : ""))).toEqual(["orders", "reporting"]);
    const loads = new Map([
      ...listed,
      [schemaListKey("pg", "reporting"), ready(schemas(["public"]))],
      [objectListKey("pg", "reporting", "public"), ready(objects([["sales", "table"]]))],
    ]);
    const sKey = schemaKey("pg", "reporting", "public");
    const withSchema = new Set([...open, sKey, folderKey(sKey, "table")]);
    expect(objectRequests(bare, withSchema, loads).map((r) => ({ database: "database" in r ? r.database : "", key: r.key }))).toEqual([
      { database: "reporting", key: objectListKey("pg", "reporting", "public") },
    ]);
    const table = build([...withSchema], loads).find((x) => x.kind === "object");
    expect(table).toMatchObject({ kind: "object", database: "reporting", object: { name: { name: "sales" } } });
    // The other open database has not loaded: its own loading row, nothing leaks across.
    expect(build([...withSchema], loads).filter((x) => x.kind === "status" && x.status === "loading")).toHaveLength(1);
  });

  it("keeps the single node of a connection with a database set, and reads no list", () => {
    const set: DbGroup[] = [{ scope: "global", label: "Global", connections: [conn({ database: "orders" })] }];
    const r = buildRows({ groups: set, expanded: new Set([connKey("pg")]), loads: listed, withheld: false });
    expect(databaseRows(r)).toEqual(["orders"]);
    expect(requestsFor(set, new Set([connKey("pg")]), false)).toEqual([]);
  });

  it("does not list databases for MySQL", () => {
    const mine: DbGroup[] = [{ scope: "global", label: "Global", connections: [my] }];
    expect(requestsFor(mine, new Set([connKey("my")]), false).map((r) => r.kind)).toEqual(["schemas"]);
  });

  it("serves the node of the default database through the connection's own pool", () => {
    const sKey = schemaKey("pg", "Postgres", "public");
    const loads = new Map<string, LoadState<CatalogData>>([
      ...listed,
      [schemaListKey("pg", ""), ready(schemas(["public"], [], "Postgres"))],
      [schemaListKey("pg", "Postgres"), ready(schemas(["public"]))],
      [schemaListKey("pg", "reporting"), ready(schemas(["public"]))],
      [objectListKey("pg", "Postgres", "public"), ready(objects([["t", "table"]]))],
      [objectListKey("pg", "reporting", "public"), ready(objects([["t", "table"]]))],
    ]);
    const open = [connKey("pg"), databaseKey("pg", "Postgres"), databaseKey("pg", "reporting"), sKey, schemaKey("pg", "reporting", "public")];
    const objectsOf = build([...open, folderKey(sKey, "table"), folderKey(schemaKey("pg", "reporting", "public"), "table")], loads).filter(
      (x) => x.kind === "object",
    );
    expect(objectsOf.map((x) => (x.kind === "object" ? x.database : ""))).toEqual(["", "reporting"]);
  });

  it("never gives two different names the same key, even with a colon in them", () => {
    expect(schemaKey("c", "a:b", "c")).not.toBe(schemaKey("c", "a", "b:c"));
    expect(objectListKey("c", "a:b", "c")).not.toBe(objectListKey("c", "a", "b:c"));
    expect(schemaListKey("c", "a:b")).not.toBe(schemaListKey("c", "a"));
    expect(schemaKey("c", "d", "public")).toBe("s:c:d:public");
  });
});
