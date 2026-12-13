// The Database connection form as data (FUG-291): the draft, its rules and what it sends. Components render it and
// call `patchDraft`; nothing else changes a draft, so the agent prefill that follows (FUG-303) sets fields through that one
// function and the same cross-field rules apply to it.
//
// Secrets: the password and the key password are write-only. A draft starts with both empty, `draftFromConnection` never
// fills them, and Save clears them. A URL goes to the host once (`parseUrl`); the draft keeps only the URL without its
// password (`url`) and the handle the host gave for the password it holds (`pendingId`).

import type { DbAuthVM, DbConnectionVM, DbParsedUrlVM, DbSaveModeVM, DbScopeVM, DbSslModeVM } from "../../../data";
import { ENGINES } from "../engines/registry";
import type { DbEngineRegistry, DbEngineSpec } from "../engines/types";
import { envLabelError, normalizeEnvLabel } from "./databaseLabels";
import { isFilterPattern } from "./databaseSchemaFilter";
import { defaultSslMode, isLoopbackHost, SSL_RANK, sslFor } from "./databaseSsl";

export * from "./databaseSchemaFilter";
export { defaultSslMode, isLoopbackHost, sslBelowDefault, sslFor } from "./databaseSsl";

export type DbConnType = "default" | "url";

export const DB_SAVE_MODE_LABEL: Readonly<Record<DbSaveModeVM, string>> = { forever: "Forever", until_restart: "Until restart", never: "Never" };
export const SSL_MODE_LABEL: Readonly<Record<DbSslModeVM, string>> = {
  disable: "Disable",
  require: "Require",
  verify_ca: "Verify CA",
  verify_full: "Verify full",
};

/** Entries and bytes the host accepts (internal/database model limits). */
export const MAX_NAME = 100;
export const MAX_HOST_BYTES = 253;
export const MAX_COMMENT = 1000;
export const MAX_FILTER_ENTRIES = 64;
export const MAX_SENSITIVE_ENTRIES = 256;
export const MAX_PATH_BYTES = 4096;

export interface DbDraft {
  /** Empty for a connection that is not saved yet. */
  readonly id: string;
  readonly name: string;
  readonly color: string;
  /** The id of an engine of the registry. */
  readonly engine: string;
  readonly connType: DbConnType;
  readonly host: string;
  /** Text, so a half-typed port is kept as typed. */
  readonly port: string;
  readonly database: string;
  readonly user: string;
  readonly auth: DbAuthVM;
  /** Write-only: never filled from a connection, cleared by Save. */
  readonly password: string;
  readonly saveMode: DbSaveModeVM;
  /** The URL the user pasted, without its password; "" when none. */
  readonly url: string;
  /** The handle of the password the host holds for the pasted URL, or "". */
  readonly pendingId: string;
  /** The SSL mode the URL asked for (or the default for its host): the held password is refused for a weaker one. */
  readonly pendingSslMode: DbSslModeVM;
  /** True once an edit made the host refuse the held password, so the form says to type it. */
  readonly pendingDropped: boolean;
  readonly comment: string;
  /** "" until the user chooses: there is no default. */
  readonly envLabel: string;
  readonly warnBeforeProdWrites: boolean;
  readonly sshConfigId: string;
  readonly sslMode: DbSslModeVM;
  /** True once the user (or a saved connection) set the mode, so a later host change no longer moves it. */
  readonly sslTouched: boolean;
  readonly caPath: string;
  readonly certPath: string;
  readonly keyPath: string;
  /** Write-only, like the password. */
  readonly keyPassword: string;
  readonly schemaFilter: readonly string[];
  /** One `schema.table.column` pattern per line. */
  readonly sensitiveText: string;
  readonly scope: DbScopeVM;
  readonly workspaceId: string;
  readonly hasPassword: boolean;
  readonly hasKeyPassword: boolean;
  readonly clearPassword: boolean;
  readonly clearKeyPassword: boolean;
}

/** Every field a caller may set through `patchDraft`. */
export type DbDraftPatch = Partial<Omit<DbDraft, "id" | "hasPassword" | "hasKeyPassword">>;

export function emptyDbDraft(workspaceId: string, engines: DbEngineRegistry = ENGINES): DbDraft {
  const spec = engines.list[0] ?? engines.get("");
  return {
    id: "",
    name: "",
    color: "",
    engine: spec.id,
    connType: "default",
    host: "",
    port: String(spec.defaultPort),
    database: "",
    user: "",
    auth: "user_password",
    password: "",
    saveMode: "forever",
    url: "",
    pendingId: "",
    pendingSslMode: sslFor(spec, "require"),
    pendingDropped: false,
    comment: "",
    envLabel: "",
    warnBeforeProdWrites: true,
    sshConfigId: "",
    sslMode: sslFor(spec, defaultSslMode("", false)),
    sslTouched: false,
    caPath: "",
    certPath: "",
    keyPath: "",
    keyPassword: "",
    schemaFilter: [],
    sensitiveText: "",
    scope: workspaceId === "" ? "global" : "workspace",
    workspaceId,
    hasPassword: false,
    hasKeyPassword: false,
    clearPassword: false,
    clearKeyPassword: false,
  };
}

/** A saved connection as a draft. Both secret fields are empty; the connection only says whether one is stored. */
export function draftFromConnection(c: DbConnectionVM, engines: DbEngineRegistry = ENGINES): DbDraft {
  return {
    ...emptyDbDraft(c.workspaceId, engines),
    id: c.id,
    name: c.name,
    color: c.color,
    engine: engines.byWire(c.engine).id,
    host: c.host,
    port: String(c.port),
    database: c.database,
    user: c.user,
    auth: c.auth,
    saveMode: c.saveMode,
    comment: c.comment,
    envLabel: c.envLabel,
    warnBeforeProdWrites: c.warnBeforeProdWrites,
    sshConfigId: c.sshConfigId,
    sslMode: c.ssl.mode,
    sslTouched: true,
    caPath: c.ssl.caPath,
    certPath: c.ssl.certPath,
    keyPath: c.ssl.keyPath,
    schemaFilter: c.schemaFilter,
    sensitiveText: c.sensitiveColumns.join("\n"),
    scope: c.scope,
    workspaceId: c.workspaceId,
    hasPassword: c.hasPassword,
    hasKeyPassword: c.hasKeyPassword,
  };
}

/**
 * The one way to change a draft. It applies the cross-field rules: a new engine moves a default port, a changed host or
 * tunnel moves an SSL mode the user has not chosen, choosing a mode fixes it, no authentication drops the typed password.
 */
export function patchDraft(draft: DbDraft, patch: DbDraftPatch, engines: DbEngineRegistry = ENGINES): DbDraft {
  const next: DbDraft = { ...draft, ...patch };
  if (patch.engine !== undefined && patch.engine !== draft.engine) {
    return finish(switchEngine(next, engines.get(draft.engine), engines.get(patch.engine), patch), patch, draft);
  }
  return finish(next, patch, draft);
}

/**
 * Changing the driver keeps what still applies and resets what does not: the port moves to the new default when it was the old default, a
 * sign-in or SSL mode the new engine lacks goes back to one it has, fields it has no place for are emptied, and the password the host holds for a
 * pasted URL is dropped (the URL was for the other engine).
 */
function switchEngine(draft: DbDraft, from: DbEngineSpec, to: DbEngineSpec, patch: DbDraftPatch): DbDraft {
  const usesPort = patch.port === undefined && draft.port === String(from.defaultPort);
  const auth: DbAuthVM = to.authKinds.includes(draft.auth) ? draft.auth : (to.authKinds[0] ?? "none");
  return {
    ...draft,
    port: usesPort ? String(to.defaultPort) : draft.port,
    auth,
    user: to.hasUser ? draft.user : "",
    password: auth === "none" ? "" : draft.password,
    sslMode: sslFor(to, draft.sslMode),
    pendingSslMode: sslFor(to, "require"),
    caPath: to.sslModes.length === 0 ? "" : draft.caPath,
    certPath: to.sslClientCert ? draft.certPath : "",
    keyPath: to.sslClientCert ? draft.keyPath : "",
    keyPassword: to.sslClientCert ? draft.keyPassword : "",
    clearKeyPassword: to.sslClientCert ? draft.clearKeyPassword : false,
    connType: to.urlSchemes.length === 0 ? "default" : draft.connType,
    url: "",
    pendingId: "",
    pendingDropped: false,
    schemaFilter: to.supportsSchemas ? draft.schemaFilter : [],
    sensitiveText: to.sensitiveColumns ? draft.sensitiveText : "",
  };
}

/**
 * True when an edit changes what the host checked the held URL password against: the host or the port, a tunnel, or an SSL mode below the
 * one the URL asked for. The host then refuses the handle, so the form drops it before it can show a refusal that explains nothing.
 */
function invalidatesPending(before: DbDraft, after: DbDraft, patch: DbDraftPatch): boolean {
  if (before.pendingId === "" || patch.pendingId !== undefined) return false;
  const moved =
    (patch.host !== undefined && patch.host.trim() !== before.host.trim()) || (patch.port !== undefined && patch.port.trim() !== before.port.trim());
  const tunnel = patch.sshConfigId !== undefined && patch.sshConfigId !== before.sshConfigId;
  const weaker = patch.sslMode !== undefined && SSL_RANK[after.sslMode] < SSL_RANK[before.pendingSslMode];
  return moved || tunnel || weaker;
}

function finish(draft: DbDraft, patch: DbDraftPatch, before: DbDraft): DbDraft {
  let next = draft;
  if (patch.sslMode !== undefined) next = { ...next, sslTouched: true };
  else if (!next.sslTouched && (patch.host !== undefined || patch.sshConfigId !== undefined)) {
    next = { ...next, sslMode: defaultSslMode(next.host, next.sshConfigId !== "") };
  }
  if (invalidatesPending(before, next, patch)) next = { ...next, pendingId: "", pendingDropped: true };
  if (patch.auth === "none") next = { ...next, password: "", pendingId: "", clearPassword: false };
  if (patch.password !== undefined && patch.password !== "") next = { ...next, clearPassword: false };
  if (patch.keyPassword !== undefined && patch.keyPassword !== "") next = { ...next, clearKeyPassword: false };
  return next;
}

/** What the form says when the held URL password was dropped. */
export const PENDING_DROPPED_TEXT = "The URL's password is not used with a tunnel or another host. Type it.";

/**
 * A save or test that fails while a URL password is held is read as the host refusing that password (invalid_connection after the
 * connection changed, password_required once it expired): the handle is dropped and the form says to type the password.
 */
export function dropPendingAfterFailure(draft: DbDraft, kind: string): DbDraft | null {
  if (draft.pendingId === "" || (kind !== "invalid_connection" && kind !== "password_required")) return null;
  return { ...draft, pendingId: "", pendingDropped: true };
}

/** Applies what ParseConnectionURL read. The password is not in `parsed`; `url` becomes the URL without one. */
export function applyParsedUrl(draft: DbDraft, parsed: DbParsedUrlVM, engines: DbEngineRegistry = ENGINES): DbDraft {
  const spec = engines.byWire(parsed.engine);
  const patch: DbDraftPatch = {
    engine: spec.id,
    host: parsed.host,
    port: String(parsed.port > 0 ? parsed.port : spec.defaultPort),
    database: parsed.database,
    user: parsed.user,
    auth: "user_password",
    // A URL without a password keeps the handle of an earlier one, unless it names another host or port: the host would refuse it.
    ...(parsed.passwordPresent ? { pendingId: parsed.pendingId, password: "" } : {}),
    ...(parsed.sslMode !== "" ? { sslMode: parsed.sslMode } : {}),
  };
  const next = patchDraft(draft, patch, engines);
  // The held password is checked against the mode the URL asked for, or the default for its host when it named none.
  const held: Partial<DbDraft> = parsed.passwordPresent
    ? { pendingSslMode: sslFor(spec, parsed.sslMode !== "" ? parsed.sslMode : defaultSslMode(next.host, next.sshConfigId !== "")), pendingDropped: false }
    : {};
  const done = { ...next, ...held };
  return { ...done, url: urlOf(done, engines) };
}

const encode = (s: string) => encodeURIComponent(s);

/** The draft as a connection URL with no password in it: what the URL field shows after a paste. */
export function urlOf(d: DbDraft, engines: DbEngineRegistry = ENGINES): string {
  const spec = engines.get(d.engine);
  const user = d.auth === "user_password" && spec.hasUser && d.user !== "" ? `${encode(d.user)}@` : "";
  const host = d.host.includes(":") && !d.host.startsWith("[") ? `[${d.host}]` : d.host;
  const port = d.port.trim() === "" ? "" : `:${d.port.trim()}`;
  const db = d.database === "" ? "" : `/${encode(d.database)}`;
  const query = spec.urlSslParam ? `?${spec.urlSslParam}=${d.sslMode.replace("_", "-")}` : "";
  return `${spec.urlScheme}://${user}${host}${port}${db}${query}`;
}

/** The port as a number, or null when it is not 1 to 65535. */
export function parseDbPort(text: string): number | null {
  const t = text.trim();
  if (!/^\d{1,5}$/.test(t)) return null;
  const n = Number(t);
  return n >= 1 && n <= 65535 ? n : null;
}

export function sensitiveColumnsOf(text: string): string[] {
  return text
    .split("\n")
    .map((l) => l.trim())
    .filter((l) => l !== "");
}

const bytes = (s: string) => new TextEncoder().encode(s).byteLength;

export interface DbDraftErrors {
  name?: string;
  host?: string;
  port?: string;
  user?: string;
  envLabel?: string;
  sshConfig?: string;
  scope?: string;
  caPath?: string;
  certPath?: string;
  keyPath?: string;
  sensitive?: string;
  schemaFilter?: string;
}

/** What the form knows about the SSH configurations: the ids it may choose for this scope. */
export interface SshChoice {
  readonly id: string;
  readonly scope: DbScopeVM;
}

export function validateDbDraft(d: DbDraft, sshConfigs: readonly SshChoice[] = [], engines: DbEngineRegistry = ENGINES): DbDraftErrors {
  const spec = engines.get(d.engine);
  const e: DbDraftErrors = {};
  const name = d.name.trim();
  if (name === "") e.name = "Enter a name.";
  else if (Array.from(name).length > MAX_NAME) e.name = `Use at most ${MAX_NAME} characters.`;
  const host = d.host.trim();
  if (host === "") e.host = "Enter the host.";
  else if (bytes(host) > MAX_HOST_BYTES || /[\s/@?#]/.test(host)) e.host = "Enter a host name or an IP address, without a path or a user.";
  if (parseDbPort(d.port) === null) e.port = "Enter a port from 1 to 65535.";
  if (d.auth === "user_password" && spec.hasUser && d.user.trim() === "") e.user = "Enter the user.";
  if (!spec.authKinds.includes(d.auth)) e.user = "This engine does not use that way of signing in.";
  const label = envLabelError(d.envLabel);
  if (label) e.envLabel = label;
  if (d.sshConfigId !== "" && d.scope === "global") {
    const chosen = sshConfigs.find((c) => c.id === d.sshConfigId);
    if (chosen && chosen.scope !== "global") e.sshConfig = "A global connection can use only a global SSH configuration.";
  }
  if (d.workspaceId === "" && d.scope === "workspace") e.scope = "No workspace is open.";
  for (const [key, value] of [
    ["caPath", d.caPath],
    ["certPath", d.certPath],
    ["keyPath", d.keyPath],
  ] as const) {
    if (bytes(value) > MAX_PATH_BYTES) e[key] = "The path is too long.";
  }
  if ((d.certPath === "") !== (d.keyPath === "") && (d.certPath !== "" || d.keyPath !== "")) {
    if (d.certPath === "") e.certPath = "A client key needs its certificate.";
    else e.keyPath = "A client certificate needs its key.";
  }
  Object.assign(e, spec.validate?.(d) ?? {});
  if (sensitiveColumnsOf(d.sensitiveText).length > MAX_SENSITIVE_ENTRIES) e.sensitive = `Use at most ${MAX_SENSITIVE_ENTRIES} patterns.`;
  else if (sensitiveColumnsOf(d.sensitiveText).some((p) => p.split(".").length !== 3))
    e.sensitive = "Each pattern is schema.table.column, with * for any run of characters.";
  if (d.schemaFilter.length > MAX_FILTER_ENTRIES) e.schemaFilter = `Show at most ${MAX_FILTER_ENTRIES} schemas, or none to show all.`;
  return e;
}

export const hasDbErrors = (e: DbDraftErrors): boolean => Object.values(e).some((v) => v !== undefined);

export type DraftWarningCode = "no_auth_ssh" | "ssl_disabled_remote";

export interface DraftWarning {
  readonly code: DraftWarningCode;
  readonly text: string;
}

/** Things the form tells the user without refusing Save. */
export function draftWarnings(d: DbDraft, engines: DbEngineRegistry = ENGINES): DraftWarning[] {
  const spec = engines.get(d.engine);
  const out: DraftWarning[] = [];
  const usesSsh = d.sshConfigId !== "";
  if (d.auth === "none" && usesSsh) {
    out.push({
      code: "no_auth_ssh",
      text: "No authentication behind an SSH tunnel: the tunnel's loopback port can be reached by any process on this machine. Require a user and password on the database.",
    });
  }
  if (spec.sslModes.length > 0 && d.sslMode === "disable" && (usesSsh || !isLoopbackHost(d.host)) && d.host.trim() !== "") {
    out.push({ code: "ssl_disabled_remote", text: "SSL is off for a server that is not on this machine: the connection is not encrypted." });
  }
  return out;
}

/** The connection the draft describes, or null when its port is not valid. Carries no secret. */
export function toConnection(d: DbDraft, engines: DbEngineRegistry = ENGINES): DbConnectionVM | null {
  const spec = engines.get(d.engine);
  const port = parseDbPort(d.port);
  if (port === null) return null;
  return {
    id: d.id,
    name: d.name.trim(),
    engine: spec.wire,
    host: d.host.trim(),
    port,
    database: d.database.trim(),
    user: d.auth === "none" || !spec.hasUser ? "" : d.user.trim(),
    auth: d.auth,
    saveMode: d.saveMode,
    sshConfigId: d.sshConfigId,
    ssl: { mode: sslFor(spec, d.sslMode), caPath: d.caPath, certPath: spec.sslClientCert ? d.certPath : "", keyPath: spec.sslClientCert ? d.keyPath : "" },
    envLabel: normalizeEnvLabel(d.envLabel),
    color: d.color,
    comment: d.comment,
    schemaFilter: d.schemaFilter,
    sensitiveColumns: sensitiveColumnsOf(d.sensitiveText),
    warnBeforeProdWrites: d.warnBeforeProdWrites,
    scope: d.scope,
    workspaceId: d.scope === "workspace" ? d.workspaceId : "",
    hasPassword: d.hasPassword,
    hasKeyPassword: d.hasKeyPassword,
    prodLike: false,
    updatedAtMs: 0,
  };
}

/** What a request carries as secrets: only fields the draft really uses. */
export function secretsOf(
  d: DbDraft,
  engines: DbEngineRegistry = ENGINES,
): { readonly password: string; readonly keyPassword: string; readonly pendingId: string } {
  const usesPassword = d.auth === "user_password";
  return {
    password: usesPassword ? d.password : "",
    keyPassword: d.keyPath === "" || !engines.get(d.engine).sslClientCert ? "" : d.keyPassword,
    // The held password is used only when none is typed.
    pendingId: usesPassword && d.password === "" ? d.pendingId : "",
  };
}

/** Whether the draft differs from the saved connection (or, for a new one, from `seed`). Secrets count: a typed one is a change. */
export function isDbDirty(d: DbDraft, saved: DbConnectionVM | undefined, engines: DbEngineRegistry = ENGINES): boolean {
  if (!saved) return true;
  if (d.password !== "" || d.keyPassword !== "" || d.pendingId !== "" || d.clearPassword || d.clearKeyPassword) return true;
  const base = draftFromConnection(saved, engines);
  const keys: (keyof DbDraft)[] = [
    "name",
    "color",
    "engine",
    "host",
    "port",
    "database",
    "user",
    "auth",
    "saveMode",
    "comment",
    "envLabel",
    "warnBeforeProdWrites",
    "sshConfigId",
    "sslMode",
    "caPath",
    "certPath",
    "keyPath",
    "sensitiveText",
  ];
  return keys.some((k) => d[k] !== base[k]) || JSON.stringify(d.schemaFilter) !== JSON.stringify(base.schemaFilter);
}
