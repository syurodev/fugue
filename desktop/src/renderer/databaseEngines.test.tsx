import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { HostDataProvider } from "./data";
import { startDataLayer } from "./data/testing/dataHarness";
import { DatabaseEditor } from "./modules/database/DatabaseEditor";
import { EnginesProvider } from "./modules/database/engines/EnginesContext";
import { ENGINES } from "./modules/database/engines/registry";
import { createEngineRegistry, type DbEngineSpec } from "./modules/database/engines/types";
import {
  applyParsedUrl,
  draftFromConnection,
  emptyDbDraft,
  hasDbErrors,
  patchDraft,
  toConnection,
  validateDbDraft,
} from "./modules/database/model/databaseModel";
import { buildRows, type DbGroup, requestsFor } from "./modules/database/model/databaseTree";

// A document store the app does not ship: no schemas, another default port, no SSL client certificate and no user name. It is registered here
// only: the screens must follow its spec with no change to a component.
const documents: DbEngineSpec = {
  id: "documents",
  wire: "mysql",
  label: "Document store",
  tag: "DOC",
  defaultPort: 27017,
  urlScheme: "docdb",
  urlSchemes: ["docdb"],
  urlPlaceholder: "docdb://host:27017/collection",
  urlSslParam: null,
  authKinds: ["none"],
  sslModes: ["disable", "require"],
  sslClientCert: false,
  tabs: ["general", "ssh"],
  databaseLabel: "Collection set",
  listsDatabases: false,
  hasUser: false,
  treeShape: "none",
  supportsSchemas: false,
  schemasHint: "",
  sensitiveColumns: false,
  workbench: ENGINES.get("postgres").workbench,
  sqlFile: ENGINES.get("postgres").sqlFile,
  validate: (d) => (d.database.trim() === "" ? { database: "Enter the collection set." } : {}),
};
const engines = createEngineRegistry([...ENGINES.list, documents]);

const ssh = () => createElement("div", { "data-part": "ssh-picker-stub" });
const editor = (seed: ReturnType<typeof emptyDbDraft>, layer: Awaited<ReturnType<typeof startDataLayer>>) =>
  renderToStaticMarkup(
    createElement(
      HostDataProvider,
      { data: layer.data },
      createElement(
        EnginesProvider,
        { engines },
        createElement(DatabaseEditor, {
          seed,
          saved: undefined,
          workspaceId: "ws",
          workspaceName: "ws",
          withheld: false,
          SshPicker: ssh,
          pickFile: undefined,
          onSaved: () => undefined,
          onDuplicated: () => undefined,
          onDeleted: () => undefined,
          onUnsavedChange: () => undefined,
        }),
      ),
    ),
  );

describe("a third engine needs no component change (FUG-291)", () => {
  const base = patchDraft(emptyDbDraft("ws", engines), { engine: "documents" }, engines);

  it("lists the engine in the registry and takes its default port, sign-in and SSL modes from the spec", () => {
    expect(engines.list.map((e) => e.id)).toEqual(["postgres", "mysql", "documents"]);
    expect(base).toMatchObject({ engine: "documents", port: "27017", auth: "none", connType: "default" });
    expect(base.sslMode).toBe("require");
  });

  it("renders its fields and its tabs: no user, no schemas or advanced tab, no SSL client certificate", async () => {
    const html = editor(base, await startDataLayer());
    expect(html).toContain("Document store");
    expect(html).toContain("Collection set");
    expect(html).not.toMatch(/>User</);
    expect(html).not.toContain("Authentication");
    expect(html).toMatch(/>General</);
    expect(html).toMatch(/>SSH\/SSL</);
    expect(html).not.toMatch(/>Schemas</);
    expect(html).not.toMatch(/>Advanced</);
    expect(html).toContain("docdb://host:27017/collection");
  });

  it("validates by the spec: no user is needed, and its own rule runs", () => {
    const filled = patchDraft(base, { name: "Docs", host: "docs.example.internal", envLabel: "dev" }, engines);
    expect(validateDbDraft(filled, [], engines)).toEqual({ database: "Enter the collection set." });
    expect(hasDbErrors(validateDbDraft(patchDraft(filled, { database: "main" }, engines), [], engines))).toBe(false);
  });

  it("sends the wire engine of its spec and no field the engine lacks", () => {
    const filled = patchDraft(base, { name: "Docs", host: "h", envLabel: "dev", database: "main", user: "ignored", certPath: "/c", keyPath: "/k" }, engines);
    expect(toConnection(filled, engines)).toMatchObject({ engine: "mysql", user: "", ssl: { certPath: "", keyPath: "" } });
  });

  it("reads a URL of its scheme into the draft, and shows it back in the engine's own form", () => {
    const d = applyParsedUrl(
      emptyDbDraft("ws", engines),
      { engine: "mysql", host: "docs.example.internal", port: 0, database: "main", user: "", sslMode: "", passwordPresent: false, pendingId: "" },
      createEngineRegistry([documents]),
    );
    expect(d).toMatchObject({ engine: "documents", port: "27017", url: "docdb://docs.example.internal:27017/main" });
    expect(engines.isUrl("docdb://x")).toBe(true);
    expect(engines.isUrl("jdbc:mysql://x")).toBe(true);
    expect(engines.isUrl("ftp://x")).toBe(false);
  });

  it("shapes the tree by the spec: a connection with nothing to list is not expandable and reads nothing", () => {
    const conn = {
      ...(toConnection(patchDraft(base, { name: "Docs", host: "h", envLabel: "dev" }, engines), engines) as NonNullable<ReturnType<typeof toConnection>>),
      id: "d1",
    };
    const groups: DbGroup[] = [{ scope: "global", label: "Global", connections: [conn] }];
    const open = new Set(["c:d1"]);
    // The connection carries the wire engine, so the registry that holds only the fake spec stands for it here.
    const alone = createEngineRegistry([documents]);
    expect(requestsFor(groups, open, false, alone)).toEqual([]);
    const rows = buildRows({ groups, expanded: open, loads: new Map(), withheld: false, engines: alone });
    expect(rows.find((r) => r.kind === "connection")).toMatchObject({ expandable: false, expanded: false });
  });
});

describe("switching the driver (FUG-291)", () => {
  const pasted = applyParsedUrl(emptyDbDraft("ws"), {
    engine: "postgres",
    host: "db.example.internal",
    port: 5432,
    database: "orders",
    user: "app",
    sslMode: "verify_full",
    passwordPresent: true,
    pendingId: "p-1",
  });

  it("moves a default port, keeps the host and database, and drops the held URL password and the URL", () => {
    const d = patchDraft(pasted, { engine: "mysql" });
    expect(d).toMatchObject({ engine: "mysql", port: "3306", host: "db.example.internal", database: "orders", user: "app", pendingId: "", url: "" });
  });

  it("keeps a port the user chose, and resets what the new engine does not have", () => {
    expect(patchDraft(patchDraft(pasted, { port: "6000" }), { engine: "mysql" }).port).toBe("6000");
    const d = patchDraft(
      patchDraft(emptyDbDraft("ws", engines), { auth: "user_password", user: "u", certPath: "/c", keyPath: "/k", keyPassword: "kp" }, engines),
      { engine: "documents" },
      engines,
    );
    expect(d).toMatchObject({ auth: "none", user: "", certPath: "", keyPath: "", keyPassword: "" });
  });

  it("keeps a connection's engine through a round trip of the host's wire value", () => {
    const c = toConnection(patchDraft(emptyDbDraft("ws"), { name: "x", host: "h", envLabel: "dev", user: "u", engine: "mysql" }));
    expect(c?.engine).toBe("mysql");
    expect(c && draftFromConnection(c).engine).toBe("mysql");
  });
});
