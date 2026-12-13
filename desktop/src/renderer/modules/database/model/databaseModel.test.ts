import { describe, expect, it } from "vitest";
import type { DbConnectionVM, DbParsedUrlVM } from "../../../data";
import {
  applyParsedUrl,
  defaultSslMode,
  draftFromConnection,
  draftWarnings,
  dropPendingAfterFailure,
  emptyDbDraft,
  hasDbErrors,
  isDbDirty,
  isLoopbackHost,
  parseDbPort,
  patchDraft,
  patternsMatching,
  schemaShown,
  secretsOf,
  sslBelowDefault,
  toConnection,
  toggleSchemaFilter,
  validateDbDraft,
} from "./databaseModel";

const connection = (patch: Partial<DbConnectionVM> = {}): DbConnectionVM => ({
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
  scope: "global",
  workspaceId: "",
  hasPassword: true,
  hasKeyPassword: false,
  prodLike: false,
  updatedAtMs: 0,
  ...patch,
});

/**
 * The same reading the host's ParseConnectionURL does for the forms the task names (postgres://, postgresql://, mysql://, jdbc:), so the
 * model is tested against the shape of a real answer. The password never leaves this function: the answer holds a handle.
 */
function hostParse(url: string): DbParsedUrlVM {
  const u = new URL(url.replace(/^jdbc:/, ""));
  const engine = u.protocol.startsWith("mysql") ? "mysql" : "postgres";
  const mode = u.searchParams.get("sslmode") ?? u.searchParams.get("ssl-mode") ?? "";
  const sslMode = (
    {
      disable: "disable",
      require: "require",
      "verify-ca": "verify_ca",
      "verify-full": "verify_full",
      VERIFY_IDENTITY: "verify_full",
      REQUIRED: "require",
    } as const
  )[mode as "disable"];
  return {
    engine,
    host: u.hostname,
    port: u.port === "" ? 0 : Number(u.port),
    database: u.pathname.replace(/^\//, ""),
    user: decodeURIComponent(u.username),
    sslMode: sslMode ?? "",
    passwordPresent: u.password !== "",
    pendingId: u.password !== "" ? "pending-1" : "",
  };
}

describe("URL paste (FUG-291)", () => {
  const paste = (url: string) => applyParsedUrl(emptyDbDraft("ws-1"), hostParse(url));

  it("fills a postgres URL with a password and sslmode, and keeps the password out of the draft", () => {
    const draft = paste("postgres://app:fixture-pw@db.example.internal:6432/orders?sslmode=verify-full");
    expect(draft).toMatchObject({
      engine: "postgres",
      host: "db.example.internal",
      port: "6432",
      database: "orders",
      user: "app",
      sslMode: "verify_full",
      sslTouched: true,
      pendingId: "pending-1",
    });
    expect(draft.password).toBe("");
    expect(draft.url).toBe("postgresql://app@db.example.internal:6432/orders?sslmode=verify-full");
    expect(JSON.stringify(draft)).not.toContain("fixture-pw");
  });

  it("fills a mysql URL and moves the default port with the engine", () => {
    const draft = paste("mysql://root:pw@mysql.example.internal/app");
    expect(draft).toMatchObject({ engine: "mysql", host: "mysql.example.internal", port: "3306", database: "app", user: "root" });
    expect(draft.url).toBe("mysql://root@mysql.example.internal:3306/app");
    expect(JSON.stringify(draft)).not.toContain('"pw"');
  });

  it("reads the jdbc forms", () => {
    expect(paste("jdbc:postgresql://pg.example.internal:5432/shop?sslmode=require")).toMatchObject({
      engine: "postgres",
      host: "pg.example.internal",
      sslMode: "require",
    });
    const my = paste("jdbc:mysql://my.example.internal:3307/shop");
    expect(my).toMatchObject({ engine: "mysql", port: "3307", database: "shop" });
  });

  it("keeps the handle of an earlier password when the next URL has none, and replaces it when one comes", () => {
    const first = paste("postgres://app:one@db.example.internal/orders");
    const edited = applyParsedUrl(first, hostParse(first.url));
    expect(edited.pendingId).toBe("pending-1");
    const again = applyParsedUrl(edited, { ...hostParse("postgres://app:two@db.example.internal/orders"), pendingId: "pending-2" });
    expect(again.pendingId).toBe("pending-2");
  });

  it("sends the held password only when none is typed", () => {
    const draft = paste("postgres://app:pw@db.example.internal/orders");
    expect(secretsOf(draft)).toMatchObject({ password: "", pendingId: "pending-1" });
    expect(secretsOf(patchDraft(draft, { password: "typed" }))).toMatchObject({ password: "typed", pendingId: "" });
  });
});

describe("SSL default (FUG-291)", () => {
  it("is require for a host that is not loopback and disable for one that is", () => {
    expect(defaultSslMode("db.example.internal", false)).toBe("require");
    for (const host of ["localhost", "127.0.0.1", "127.8.9.1", "::1", "[::1]", "LOCALHOST"]) expect(isLoopbackHost(host)).toBe(true);
    expect(defaultSslMode("127.0.0.1", false)).toBe("disable");
    expect(isLoopbackHost("127.0.0.1.evil.example")).toBe(false);
  });

  it("treats a connection that uses SSH as not loopback", () => {
    expect(defaultSslMode("127.0.0.1", true)).toBe("require");
    const d = patchDraft(patchDraft(emptyDbDraft(""), { host: "127.0.0.1" }), { sshConfigId: "ssh-1" });
    expect(d.sslMode).toBe("require");
  });

  it("follows the host until the user chooses a mode, and not after", () => {
    const loop = patchDraft(emptyDbDraft(""), { host: "localhost" });
    expect(loop.sslMode).toBe("disable");
    expect(patchDraft(loop, { host: "db.example.internal" }).sslMode).toBe("require");
    const chosen = patchDraft(loop, { sslMode: "verify_ca" });
    expect(chosen.sslTouched).toBe(true);
    expect(patchDraft(chosen, { host: "elsewhere.example.internal" }).sslMode).toBe("verify_ca");
  });

  it("starts as require for a blank host, and flags a disabled mode below the default", () => {
    expect(emptyDbDraft("").sslMode).toBe("require");
    const weak = patchDraft(patchDraft(emptyDbDraft(""), { host: "db.example.internal" }), { sslMode: "disable" });
    expect(sslBelowDefault(weak)).toBe(true);
    expect(draftWarnings(weak).map((w) => w.code)).toContain("ssl_disabled_remote");
    expect(sslBelowDefault(patchDraft(weak, { sslMode: "require" }))).toBe(false);
  });
});

describe("validation (FUG-291)", () => {
  const valid = patchDraft(emptyDbDraft("ws-1"), { name: "Orders", host: "db.example.internal", user: "app", envLabel: "dev" });

  it("accepts a complete draft", () => {
    expect(hasDbErrors(validateDbDraft(valid))).toBe(false);
  });

  it("has no environment label by default and refuses to save without one", () => {
    expect(emptyDbDraft("").envLabel).toBe("");
    const errors = validateDbDraft(patchDraft(valid, { envLabel: "" }));
    expect(errors.envLabel).toMatch(/Choose/);
    expect(validateDbDraft(patchDraft(valid, { envLabel: "   " })).envLabel).toBeDefined();
  });

  it("accepts a custom label and bounds it", () => {
    expect(validateDbDraft(patchDraft(valid, { envLabel: "Perf-Lab" })).envLabel).toBeUndefined();
    expect(validateDbDraft(patchDraft(valid, { envLabel: "x".repeat(33) })).envLabel).toBeDefined();
    expect(validateDbDraft(patchDraft(valid, { envLabel: "pr‮od" })).envLabel).toBeDefined();
  });

  it("checks name, host, port and user", () => {
    const errors = validateDbDraft(patchDraft(emptyDbDraft(""), { port: "70000", envLabel: "dev" }));
    expect(errors).toMatchObject({ name: expect.any(String), host: expect.any(String), port: expect.any(String), user: expect.any(String) });
    expect(validateDbDraft(patchDraft(valid, { host: "user@host/db" })).host).toBeDefined();
    // No authentication needs no user.
    expect(validateDbDraft(patchDraft(valid, { auth: "none", user: "" })).user).toBeUndefined();
  });

  it("parses a port as 1 to 65535 only", () => {
    expect(parseDbPort("5432")).toBe(5432);
    for (const bad of ["", "0", "65536", "54a", "-1", "5432.0"]) expect(parseDbPort(bad)).toBeNull();
  });

  it("warns about no authentication behind an SSH tunnel, but still lets the draft save", () => {
    const d = patchDraft(valid, { auth: "none", sshConfigId: "ssh-1" });
    expect(draftWarnings(d).map((w) => w.code)).toContain("no_auth_ssh");
    expect(hasDbErrors(validateDbDraft(d, [{ id: "ssh-1", scope: "global" }]))).toBe(false);
    expect(draftWarnings(patchDraft(valid, { auth: "none" })).map((w) => w.code)).not.toContain("no_auth_ssh");
  });

  it("lets a global connection name only a global SSH configuration", () => {
    const global = patchDraft(valid, { scope: "global", sshConfigId: "ssh-ws" });
    expect(validateDbDraft(global, [{ id: "ssh-ws", scope: "workspace" }]).sshConfig).toBeDefined();
    expect(validateDbDraft(patchDraft(global, { scope: "workspace" }), [{ id: "ssh-ws", scope: "workspace" }]).sshConfig).toBeUndefined();
  });

  it("wants a client certificate and key together, and sensitive patterns of three parts", () => {
    expect(validateDbDraft(patchDraft(valid, { keyPath: "/k.pem" })).certPath).toBeDefined();
    expect(validateDbDraft(patchDraft(valid, { certPath: "/c.pem" })).keyPath).toBeDefined();
    expect(validateDbDraft(patchDraft(valid, { sensitiveText: "public.users.email\nusers.email" })).sensitive).toBeDefined();
    expect(validateDbDraft(patchDraft(valid, { sensitiveText: "public.users.*" })).sensitive).toBeUndefined();
  });
});

describe("draft and connection (FUG-291)", () => {
  it("never fills a secret from a connection and lowers the label as the host does", () => {
    const d = draftFromConnection(connection({ hasPassword: true, hasKeyPassword: true }));
    expect(d.password).toBe("");
    expect(d.keyPassword).toBe("");
    expect(d.hasPassword).toBe(true);
    expect(toConnection(patchDraft(d, { envLabel: " PROD " }))?.envLabel).toBe("prod");
  });

  it("moves a default port with the engine but not a chosen one", () => {
    expect(patchDraft(emptyDbDraft(""), { engine: "mysql" }).port).toBe("3306");
    expect(patchDraft(patchDraft(emptyDbDraft(""), { port: "6000" }), { engine: "mysql" }).port).toBe("6000");
  });

  it("drops typed secrets when authentication is turned off", () => {
    const d = patchDraft(patchDraft(emptyDbDraft(""), { password: "x", keyPath: "/k", keyPassword: "y" }), { auth: "none" });
    expect(secretsOf(d)).toEqual({ password: "", keyPassword: "y", pendingId: "" });
    expect(d.password).toBe("");
  });

  it("is dirty for a typed secret and for a changed field, and clean for the saved values", () => {
    const saved = connection();
    const d = draftFromConnection(saved);
    expect(isDbDirty(d, saved)).toBe(false);
    expect(isDbDirty(patchDraft(d, { password: "p" }), saved)).toBe(true);
    expect(isDbDirty(patchDraft(d, { comment: "x" }), saved)).toBe(true);
    expect(isDbDirty(d, undefined)).toBe(true);
  });

  it("returns null for a connection whose port is not valid", () => {
    expect(toConnection(patchDraft(emptyDbDraft(""), { port: "x" }))).toBeNull();
  });
});

describe("the held URL password (FUG-291)", () => {
  const pasted = () => applyParsedUrl(emptyDbDraft("ws-1"), hostParse("postgres://app:pw@db.example.internal:5432/orders?sslmode=verify-full"));

  it("is dropped when a tunnel is added after the paste, with the form told to ask for the password", () => {
    const d = patchDraft(pasted(), { sshConfigId: "ssh-1" });
    expect(d).toMatchObject({ pendingId: "", pendingDropped: true });
    expect(secretsOf(d).pendingId).toBe("");
  });

  it("is dropped when the host or the port is edited after the paste, and kept for an edit that changes neither", () => {
    expect(patchDraft(pasted(), { host: "other.example.internal" })).toMatchObject({ pendingId: "", pendingDropped: true });
    expect(patchDraft(pasted(), { port: "6432" })).toMatchObject({ pendingId: "", pendingDropped: true });
    expect(patchDraft(pasted(), { name: "Orders", host: "db.example.internal" })).toMatchObject({ pendingId: "pending-1", pendingDropped: false });
  });

  it("is dropped when SSL is weakened below what the URL asked for, but not when it is raised or kept", () => {
    expect(patchDraft(pasted(), { sslMode: "require" })).toMatchObject({ pendingId: "", pendingDropped: true });
    expect(patchDraft(pasted(), { sslMode: "verify_full" }).pendingId).toBe("pending-1");
    const noMode = applyParsedUrl(emptyDbDraft(""), hostParse("postgres://app:pw@db.example.internal/orders"));
    expect(noMode.pendingSslMode).toBe("require");
    expect(patchDraft(noMode, { sslMode: "disable" }).pendingId).toBe("");
  });

  it("is dropped by a second URL that names another host without a password, and replaced by one that has a password", () => {
    expect(applyParsedUrl(pasted(), hostParse("postgres://app@elsewhere.example.internal/orders"))).toMatchObject({ pendingId: "", pendingDropped: true });
    expect(applyParsedUrl(pasted(), { ...hostParse("postgres://app:two@elsewhere.example.internal/orders"), pendingId: "pending-2" })).toMatchObject({
      pendingId: "pending-2",
      pendingDropped: false,
    });
  });

  it("reads a refused save or test as the dropped password, and only while one is held", () => {
    expect(dropPendingAfterFailure(pasted(), "invalid_connection")).toMatchObject({ pendingId: "", pendingDropped: true });
    expect(dropPendingAfterFailure(pasted(), "password_required")).toMatchObject({ pendingId: "" });
    expect(dropPendingAfterFailure(pasted(), "name_taken")).toBeNull();
    expect(dropPendingAfterFailure(emptyDbDraft(""), "invalid_connection")).toBeNull();
  });
});

describe("schema filter (FUG-291)", () => {
  const all = ["public", "audit", "tmp"];

  it("writes every other schema when one is unchecked, and returns to show-all when all are checked again", () => {
    const hidden = toggleSchemaFilter([], all, "tmp", false);
    expect(hidden).toEqual(["public", "audit"]);
    expect(schemaShown(hidden, "tmp")).toBe(false);
    expect(schemaShown([], "tmp")).toBe(true);
    expect(toggleSchemaFilter(hidden, all, "tmp", true)).toEqual([]);
  });

  it("lets a schema the saved filter hides be ticked again from the unfiltered list, without re-including the others", () => {
    // The saved filter shows only public; the unfiltered list has three schemas.
    expect(toggleSchemaFilter(["public"], all, "audit", true)).toEqual(["public", "audit"]);
    // Unticking and re-ticking one of two never collapses to "show all" while a third stays hidden.
    const afterUntick = toggleSchemaFilter(["public", "audit"], all, "audit", false);
    expect(afterUntick).toEqual(["public"]);
    expect(toggleSchemaFilter(afterUntick, all, "audit", true)).toEqual(["public", "audit"]);
  });

  it("keeps pattern entries, and collapses only when every schema shows and no pattern remains", () => {
    expect(toggleSchemaFilter(["public", "tmp_*"], all, "audit", true)).toEqual(["public", "audit", "tmp_*"]);
    expect(toggleSchemaFilter(["public", "audit", "tmp"], all, "tmp", true)).toEqual([]);
    expect(toggleSchemaFilter(["public", "audit", "*"], all, "tmp", true)).toEqual(["public", "audit", "tmp", "*"]);
  });

  it("matches patterns the way the host does", () => {
    expect(schemaShown(["tmp_*"], "tmp_7")).toBe(true);
    expect(schemaShown(["tmp_*"], "public")).toBe(false);
    expect(schemaShown(["*_log"], "audit_log")).toBe(true);
    expect(schemaShown(["a*c"], "abbc")).toBe(true);
    expect(schemaShown(["a*c"], "abbd")).toBe(false);
    expect(schemaShown(["orders.pub*"], "public", "orders")).toBe(true);
    expect(patternsMatching(["public", "pub*", "x*"], "public")).toEqual(["pub*"]);
  });
});
