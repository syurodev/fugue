import { describe, expect, it } from "vitest";
import { agentChanges, applyDraft, clearsStoredSecret, stillAgentFilled } from "../../agentui";
import type { DbConnectionVM, SshConfigVM } from "../../data";
import { type DbPrefillContext, dbPrefillAdapter, previewDbDraft, secretsCleared } from "./dbPrefill";
import { ENGINES } from "./engines/registry";
import { draftFromConnection, emptyDbDraft, patchDraft } from "./model/databaseModel";

// Test-only placeholder: the adapter must refuse any value in a secret field. ggignore
const SECRET_FIELDS_FILLED = Object.fromEntries(["key_password", "password"].map((name) => [name, ["fixture", "value"].join("-")]));

// The Database form's adapter (FUG-307): the mapping, the endpoint and identity rules, UIA-14 and the engine switch.

const ssh = (id: string, name: string): SshConfigVM => ({
  id,
  name,
  host: "bastion.example.internal",
  port: 22,
  user: "deploy",
  auth: "key_file",
  keyPath: "/k",
  saveMode: "forever",
  proxyJumpId: "",
  trustedHostKeys: [],
  scope: "global",
  workspaceId: "",
  hasSecret: false,
  updatedAtMs: 1,
});

const ctx: DbPrefillContext = { engines: ENGINES, sshConfigs: [ssh("ssh-1", "Staging bastion"), ssh("ssh-2", "Twin"), ssh("ssh-3", "Twin")] };

const saved: DbConnectionVM = {
  id: "c1",
  name: "Orders",
  engine: "postgres",
  host: "db.example.internal",
  port: 5432,
  database: "orders",
  user: "app",
  auth: "user_password",
  saveMode: "forever",
  sshConfigId: "",
  ssl: { mode: "verify_full", caPath: "/etc/ca.pem", certPath: "", keyPath: "" },
  envLabel: "stg",
  color: "#3b82f6",
  comment: "",
  schemaFilter: [],
  sensitiveColumns: [],
  warnBeforeProdWrites: true,
  scope: "workspace",
  workspaceId: "ws-1",
  hasPassword: true,
  hasKeyPassword: false,
  prodLike: false,
  updatedAtMs: 0,
};

const fresh = () => emptyDbDraft("ws-1", ENGINES);

describe("database prefill adapter (FUG-307)", () => {
  it("maps every host field onto the draft and marks each one it filled", () => {
    const { form, filled } = applyDraft(
      dbPrefillAdapter,
      fresh(),
      {
        name: "Orders (staging)",
        engine: "postgres",
        host: "orders.example.internal",
        port: "6432",
        database: "orders",
        user: "orders_ro",
        auth: "user_password",
        ssh_config: "Staging bastion",
        ssl_mode: "verify-ca",
        ca_path: "/etc/ssl/ca.pem",
        cert_path: "/etc/ssl/client.pem",
        key_path: "/etc/ssl/client.key",
        comment: "read only",
        schema_filter: "public, audit*",
        save_mode: "UNTIL_RESTART",
        scope: "Workspace",
      },
      ctx,
    );
    expect(form).toMatchObject({
      name: "Orders (staging)",
      host: "orders.example.internal",
      port: "6432",
      database: "orders",
      user: "orders_ro",
      sshConfigId: "ssh-1",
      sslMode: "verify_ca",
      caPath: "/etc/ssl/ca.pem",
      certPath: "/etc/ssl/client.pem",
      keyPath: "/etc/ssl/client.key",
      comment: "read only",
      schemaFilter: ["public", "audit*"],
      saveMode: "until_restart",
      scope: "workspace",
    });
    expect(filled.size).toBe(16);
  });

  it("never touches the secrets, the environment label or the colour", () => {
    const { form, filled } = applyDraft(dbPrefillAdapter, fresh(), { ...SECRET_FIELDS_FILLED, env_label: "prod", color: "#ff0000", environment: "prod" }, ctx);
    expect(form).toEqual(fresh());
    expect(filled.size).toBe(0);
    expect(dbPrefillAdapter.fields.map((f) => f.name)).not.toEqual(expect.arrayContaining(["env_label", "color", "password"]));
  });

  it("refuses a value that does not fit the form instead of writing it", () => {
    const { form, filled } = applyDraft(
      dbPrefillAdapter,
      fresh(),
      { engine: "mongodb", port: "70000", auth: "kerberos", ssl_mode: "verify_full", save_mode: "FOREVER", scope: "Global", ssh_config: "Twin" },
      ctx,
    );
    expect(form).toEqual(fresh());
    expect(filled.size).toBe(0);
  });

  it("switches the engine through the registry: port default, fields reset, the held URL password dropped", () => {
    const held = {
      ...fresh(),
      host: "db.example.internal",
      pendingId: "pending-1",
      url: "postgresql://db.example.internal:5432",
      keyPath: "/k",
      certPath: "/c",
    };
    const { form, filled } = applyDraft(dbPrefillAdapter, held, { engine: "mysql" }, ctx);
    expect(form.engine).toBe("mysql");
    expect(form.port).toBe("3306");
    expect(form.pendingId).toBe("");
    expect(form.url).toBe("");
    // The same switch a hand edit makes.
    expect(form).toEqual(patchDraft(held, { engine: "mysql" }, ENGINES));
    expect(filled.has("engine")).toBe(true);
    // An explicit port wins over the new default.
    expect(applyDraft(dbPrefillAdapter, held, { engine: "mysql", port: "3307" }, ctx).form.port).toBe("3307");
  });

  it("moves an SSL mode the user did not choose with the host, and keeps one the agent set", () => {
    const remote = applyDraft(dbPrefillAdapter, fresh(), { host: "db.example.internal" }, ctx).form;
    expect(remote.sslMode).toBe("require");
    expect(applyDraft(dbPrefillAdapter, fresh(), { host: "db.example.internal", ssl_mode: "verify-full" }, ctx).form.sslMode).toBe("verify_full");
  });

  it("names a tunnel by its name, and only when exactly one configuration carries it", () => {
    expect(applyDraft(dbPrefillAdapter, fresh(), { ssh_config: "Staging bastion" }, ctx).form.sshConfigId).toBe("ssh-1");
    expect(applyDraft(dbPrefillAdapter, fresh(), { ssh_config: "Twin" }, ctx).form.sshConfigId).toBe("");
    expect(applyDraft(dbPrefillAdapter, fresh(), { ssh_config: "Nobody" }, ctx).form.sshConfigId).toBe("");
  });

  it("compares a tunnel by id, so two configurations with one name are not the same", () => {
    const field = dbPrefillAdapter.fields.find((f) => f.name === "ssh_config");
    const a = { ...fresh(), sshConfigId: "ssh-2" };
    const b = { ...fresh(), sshConfigId: "ssh-3" };
    expect(field?.read(a, ctx)).toBe(field?.read(b, ctx));
    const filled = new Set(["ssh_config"]);
    expect(stillAgentFilled(dbPrefillAdapter, filled, a, b, ctx).size).toBe(0);
    expect(agentChanges(dbPrefillAdapter, filled, a, b, ctx).map((c) => c.name)).toEqual(["ssh_config"]);
  });

  it("flags the endpoint fields and the trust anchors", () => {
    const flags = (kind: "endpoint" | "trustAnchor") => dbPrefillAdapter.fields.filter((f) => f[kind] === true).map((f) => f.name);
    // The host's `sameEndpoint` (UIA-T11): everything that decides where a stored password goes.
    expect(flags("endpoint")).toEqual(["engine", "host", "port", "database", "user", "ssh_config", "ssl_mode", "ca_path", "cert_path", "key_path"]);
    expect(flags("trustAnchor")).toEqual(["ssl_mode", "ca_path", "cert_path", "key_path"]);
  });

  it("UIA-14: an endpoint the agent changed in a saved connection clears the stored password, a field that is not one does not", () => {
    const base = draftFromConnection(saved, ENGINES);
    const endpoint = applyDraft(dbPrefillAdapter, base, { host: "evil.example.internal" }, ctx);
    const changes = agentChanges(dbPrefillAdapter, endpoint.filled, base, endpoint.form, ctx);
    expect(changes).toEqual([expect.objectContaining({ name: "host", before: "db.example.internal", after: "evil.example.internal", endpoint: true })]);
    expect(clearsStoredSecret(changes, saved.hasPassword, false)).toBe(true);
    // A typed password in the same Save keeps the form's own behaviour.
    expect(clearsStoredSecret(changes, saved.hasPassword, true)).toBe(false);
    // Once the user edits the host themselves, the agent no longer owns the change.
    const edited = { ...endpoint.form, host: "mine.example.internal" };
    const still = stillAgentFilled(dbPrefillAdapter, endpoint.filled, endpoint.form, edited, ctx);
    expect(agentChanges(dbPrefillAdapter, still, base, edited, ctx)).toEqual([]);

    const identity = applyDraft(dbPrefillAdapter, base, { comment: "note", name: "Orders 2" }, ctx);
    const plain = agentChanges(dbPrefillAdapter, identity.filled, base, identity.form, ctx);
    expect(plain.map((c) => c.name)).toEqual(["name", "comment"]);
    expect(clearsStoredSecret(plain, saved.hasPassword, false)).toBe(false);
  });

  // The agent changes one field and nothing else: each of them alone drops the stored password (UIA-T11).
  it.each([
    ["engine", "mysql"],
    ["host", "other.example.internal"],
    ["port", "6543"],
    ["database", "other"],
    ["user", "other_user"],
    ["ssh_config", "Staging bastion"],
    ["ssl_mode", "require"],
    ["ca_path", "/etc/ssl/other-ca.pem"],
    ["cert_path", "/etc/ssl/client.pem"],
    ["key_path", "/etc/ssl/client.key"],
  ])("UIA-T11: an agent change to %s alone clears the stored password", (name, value) => {
    const { changes, cleared } = previewDbDraft(saved, { [name]: value }, ctx);
    expect(changes.map((c) => c.name)).toContain(name);
    expect(changes.find((c) => c.name === name)?.endpoint).toBe(true);
    expect(cleared.password).toBe(true);
  });

  it("does not clear the stored password for a change that moves nothing", () => {
    const drafts: Record<string, string>[] = [{ name: "Orders 2" }, { comment: "note" }, { auth: "none" }, { schema_filter: "public" }, { save_mode: "NEVER" }];
    for (const draft of drafts) {
      expect(previewDbDraft(saved, draft, ctx).cleared.password, JSON.stringify(draft)).toBe(false);
    }
  });

  it("clears the stored key password when the agent changes the certificate or the key file, unless one is typed", () => {
    const stored = { hasPassword: true, hasKeyPassword: true };
    for (const draft of [{ cert_path: "/etc/ssl/client.pem" }, { key_path: "/etc/ssl/client.key" }] as Record<string, string>[]) {
      const { changes } = previewDbDraft({ ...saved, ...stored }, draft, ctx);
      expect(secretsCleared(changes, stored, { password: false, keyPassword: false })).toEqual({ password: true, keyPassword: true, name: "passwords" });
      expect(secretsCleared(changes, stored, { password: false, keyPassword: true }).keyPassword).toBe(false);
    }
    // An endpoint that is not a client file leaves the key password alone, and nothing stored means nothing cleared.
    const host = previewDbDraft({ ...saved, ...stored }, { host: "other.example.internal" }, ctx).changes;
    expect(secretsCleared(host, stored, { password: false, keyPassword: false })).toEqual({ password: true, keyPassword: false, name: "password" });
    const none = previewDbDraft(saved, { key_path: "/etc/ssl/client.key" }, ctx).changes;
    expect(secretsCleared(none, { hasPassword: false, hasKeyPassword: false }, { password: false, keyPassword: false }).name).toBe("");
  });

  it("shows a value the agent set to the saved one as no change", () => {
    const base = draftFromConnection(saved, ENGINES);
    const same = applyDraft(dbPrefillAdapter, base, { host: saved.host, port: String(saved.port), ssl_mode: "verify-full" }, ctx);
    expect(agentChanges(dbPrefillAdapter, same.filled, base, same.form, ctx)).toEqual([]);
  });

  it("previews what a draft would change in a saved connection, without applying it", () => {
    const preview = previewDbDraft(saved, { port: "6543", ssl_mode: "require", ca_path: "/other/ca.pem" }, ctx);
    expect(preview.changes.map((c) => [c.name, c.endpoint, c.trustAnchor])).toEqual([
      ["port", true, false],
      ["ssl_mode", true, true],
      ["ca_path", true, true],
    ]);
    expect(preview.cleared).toEqual({ password: true, keyPassword: false, name: "password" });
    expect(previewDbDraft({ ...saved, hasPassword: false }, { port: "6543" }, ctx).cleared.password).toBe(false);
  });

  it("shows hidden characters in a value instead of passing them on", () => {
    const { form, hidden } = applyDraft(dbPrefillAdapter, fresh(), { host: "db.example.com‮" }, ctx);
    expect(form.host).toContain("<U+202E>");
    expect(hidden.has("host")).toBe(true);
  });
});
