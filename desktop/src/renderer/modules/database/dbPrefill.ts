// The Database connection form's prefill adapter (agent-ui §3.3, UIA-14, FUG-307). It maps the host's `database.connection` fields
// onto the draft. The password and the client key password are not here: the form leaves them empty and the user types them (UIA-05),
// and the environment label and the colour are the user's choice alone. Every value goes in through `patchDraft`, so the engine
// switching rules (port default, fields the engine lacks reset, the password held for a pasted URL dropped) and the SSL default rules
// apply to the agent as they do to a hand edit. Every field that decides where a stored password would go is an endpoint (UIA-T11,
// the host's `sameEndpoint`): the driver, host, port, database, user, SSH config, SSL mode and the CA, certificate and key files.
// The SSL mode and the three files are also trust anchors.

import { type AgentChange, agentChanges, applyDraft, clearsStoredSecret, type PrefillAdapter, type PrefillField } from "../../agentui";
import type { DbAuthVM, DbConnectionVM, DbSaveModeVM, DbSslModeVM, SshConfigVM } from "../../data";
import type { DbEngineRegistry } from "./engines/types";
import { DB_SAVE_MODE_LABEL, type DbDraft, draftFromConnection, parseDbPort, patchDraft, SSL_MODE_LABEL } from "./model/databaseModel";

/** What the adapter needs besides the form: the engines, and the SSH configurations a tunnel is named from. */
export interface DbPrefillContext {
  readonly engines: DbEngineRegistry;
  readonly sshConfigs: readonly SshConfigVM[];
}

type Field = PrefillField<DbDraft, DbPrefillContext>;

const AUTH_WIRE: Readonly<Record<string, DbAuthVM>> = { user_password: "user_password", none: "none" };
const AUTH_TEXT: Readonly<Record<DbAuthVM, string>> = { user_password: "User & Password", none: "No auth" };
const SSL_WIRE: Readonly<Record<string, DbSslModeVM>> = { disable: "disable", require: "require", "verify-ca": "verify_ca", "verify-full": "verify_full" };
/** The agent may only choose a mode that keeps the password less (UIA-16): never forever. */
const SAVE_MODE_WIRE: Readonly<Record<string, DbSaveModeVM>> = { NEVER: "never", UNTIL_RESTART: "until_restart" };

/** A field written as text through the one setter, or null when the engine has no place for it. */
const via = (name: string, label: string, key: "name" | "database" | "comment", endpoint = false): Field => ({
  name,
  label,
  ...(endpoint ? { endpoint: true } : {}),
  read: (form) => form[key],
  write: (form, value, ctx) => patchDraft(form, { [key]: value }, ctx.engines),
});

const sslPath = (name: string, label: string, key: "caPath" | "certPath" | "keyPath"): Field => ({
  name,
  label,
  endpoint: true,
  trustAnchor: true,
  read: (form) => form[key],
  // A mode of "disable" keeps no file, and an engine without a client certificate has no place for these two.
  write: (form, value, ctx) => {
    const spec = ctx.engines.get(form.engine);
    const fits = key === "caPath" ? spec.sslModes.length > 0 : spec.sslClientCert;
    return fits ? patchDraft(form, { [key]: value }, ctx.engines) : null;
  },
});

export const DB_FIELDS: readonly Field[] = [
  via("name", "Name", "name"),
  {
    name: "engine",
    label: "Driver",
    endpoint: true,
    identity: (form) => form.engine,
    read: (form, ctx) => ctx.engines.get(form.engine).label,
    // Through the registry: a changed engine follows the switching rules of D1d. A name no engine of this build has is refused.
    write: (form, value, ctx) => {
      const spec = ctx.engines.list.find((e) => e.wire === value);
      return spec ? patchDraft(form, { engine: spec.id }, ctx.engines) : null;
    },
  },
  {
    name: "host",
    label: "Host",
    endpoint: true,
    read: (form) => form.host,
    write: (form, value, ctx) => patchDraft(form, { host: value }, ctx.engines),
  },
  {
    name: "port",
    label: "Port",
    endpoint: true,
    read: (form) => form.port,
    write: (form, value, ctx) => (parseDbPort(value) === null ? null : patchDraft(form, { port: value.trim() }, ctx.engines)),
  },
  via("database", "Database", "database", true),
  {
    name: "user",
    label: "User",
    endpoint: true,
    read: (form) => form.user,
    write: (form, value, ctx) => (ctx.engines.get(form.engine).hasUser ? patchDraft(form, { user: value }, ctx.engines) : null),
  },
  {
    name: "auth",
    label: "Authentication",
    read: (form) => AUTH_TEXT[form.auth],
    write: (form, value, ctx) => {
      const auth = AUTH_WIRE[value];
      return auth !== undefined && ctx.engines.get(form.engine).authKinds.includes(auth) ? patchDraft(form, { auth }, ctx.engines) : null;
    },
  },
  {
    name: "ssh_config",
    label: "SSH configuration",
    endpoint: true,
    // Two configurations can share a name: the tunnel is the same only when it is the same item.
    identity: (form) => form.sshConfigId,
    read: (form, ctx) => (form.sshConfigId === "" ? "None" : (ctx.sshConfigs.find((c) => c.id === form.sshConfigId)?.name ?? "Unavailable configuration")),
    // The host sends the configuration's name; one saved configuration must carry it, or nothing is set.
    write: (form, value, ctx) => {
      const named = ctx.sshConfigs.filter((c) => c.name === value);
      const [only] = named;
      return named.length === 1 && only ? patchDraft(form, { sshConfigId: only.id }, ctx.engines) : null;
    },
  },
  {
    name: "ssl_mode",
    label: "SSL mode",
    endpoint: true,
    trustAnchor: true,
    read: (form) => SSL_MODE_LABEL[form.sslMode],
    write: (form, value, ctx) => {
      const mode = SSL_WIRE[value];
      return mode !== undefined && ctx.engines.get(form.engine).sslModes.includes(mode) ? patchDraft(form, { sslMode: mode }, ctx.engines) : null;
    },
  },
  sslPath("ca_path", "CA file", "caPath"),
  sslPath("cert_path", "Client certificate file", "certPath"),
  sslPath("key_path", "Client key file", "keyPath"),
  via("comment", "Comment", "comment"),
  {
    name: "schema_filter",
    label: "Schemas to show",
    read: (form) => form.schemaFilter.join(", "),
    write: (form, value, ctx) => {
      if (!ctx.engines.get(form.engine).supportsSchemas) return null;
      return patchDraft(form, { schemaFilter: value.split(",").map((e) => e.trim()) }, ctx.engines);
    },
  },
  {
    name: "save_mode",
    label: "Save password",
    read: (form) => DB_SAVE_MODE_LABEL[form.saveMode],
    write: (form, value, ctx) => {
      const mode = SAVE_MODE_WIRE[value];
      return mode === undefined ? null : patchDraft(form, { saveMode: mode }, ctx.engines);
    },
  },
  {
    name: "scope",
    label: "Scope",
    // A saved connection's scope cannot change, and the agent may only choose the workspace (UIA-16).
    read: (form) => (form.scope === "workspace" ? "Workspace" : "Global"),
    write: (form, value, ctx) =>
      value === "Workspace" && form.id === "" && form.workspaceId !== "" ? patchDraft(form, { scope: "workspace" }, ctx.engines) : null,
  },
];

export const dbPrefillAdapter: PrefillAdapter<DbDraft, DbPrefillContext> = { screen: "database.connection", fields: DB_FIELDS };

/** The files that unlock the client key: a change to either one means the stored key password no longer belongs to them. */
const KEY_FILES: ReadonlySet<string> = new Set(["cert_path", "key_path"]);

/** Which stored secrets Save drops because of what the agent changed (UIA-14), and what to call them in the warning. */
export interface SecretsCleared {
  readonly password: boolean;
  readonly keyPassword: boolean;
  /** "password", "client key password" or "passwords"; empty when nothing is cleared. */
  readonly name: string;
}

/** A typed password or key password in the same Save keeps the form's own behaviour for that secret. */
export function secretsCleared(
  changes: readonly AgentChange[],
  stored: { readonly hasPassword: boolean; readonly hasKeyPassword: boolean },
  typed: { readonly password: boolean; readonly keyPassword: boolean },
): SecretsCleared {
  const password = clearsStoredSecret(changes, stored.hasPassword, typed.password);
  const keyPassword = clearsStoredSecret(
    changes.filter((c) => KEY_FILES.has(c.name)),
    stored.hasKeyPassword,
    typed.keyPassword,
  );
  const name = password && keyPassword ? "passwords" : keyPassword ? "client key password" : password ? "password" : "";
  return { password, keyPassword, name };
}

/** What a draft would change in a saved connection, for the question asked before it is applied (UIA-15). Nothing is applied. */
export function previewDbDraft(
  saved: DbConnectionVM,
  draft: Readonly<Record<string, string>>,
  context: DbPrefillContext,
): { readonly changes: readonly AgentChange[]; readonly cleared: SecretsCleared } {
  const base = draftFromConnection(saved, context.engines);
  const { form, filled } = applyDraft(dbPrefillAdapter, base, draft, context);
  const changes = agentChanges(dbPrefillAdapter, filled, base, form, context);
  return { changes, cleared: secretsCleared(changes, saved, { password: false, keyPassword: false }) };
}
