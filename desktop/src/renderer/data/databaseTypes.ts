// View models and failures of the Database module (FUG-291). The proto messages stop at the mappers in
// databaseActions.ts; the views see these. A connection never carries a password, a key password or a DSN: only
// `hasPassword` and `hasKeyPassword`.

import { Code, ConnectError } from "@connectrpc/connect";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import { publicCodeOf } from "../rpc/errorDetails";

export type DbEngineVM = "postgres" | "mysql";
export type DbAuthVM = "user_password" | "none";
export type DbSaveModeVM = "forever" | "until_restart" | "never";
export type DbSslModeVM = "disable" | "require" | "verify_ca" | "verify_full";
export type DbScopeVM = "global" | "workspace";

export interface DbSslVM {
  readonly mode: DbSslModeVM;
  readonly caPath: string;
  readonly certPath: string;
  readonly keyPath: string;
}

export interface DbConnectionVM {
  readonly id: string;
  readonly name: string;
  readonly engine: DbEngineVM;
  readonly host: string;
  readonly port: number;
  readonly database: string;
  readonly user: string;
  readonly auth: DbAuthVM;
  readonly saveMode: DbSaveModeVM;
  readonly sshConfigId: string;
  readonly ssl: DbSslVM;
  /** Lower case, as the host stores it. */
  readonly envLabel: string;
  /** `#rrggbb` or "". */
  readonly color: string;
  readonly comment: string;
  readonly schemaFilter: readonly string[];
  readonly sensitiveColumns: readonly string[];
  readonly warnBeforeProdWrites: boolean;
  readonly scope: DbScopeVM;
  readonly workspaceId: string;
  readonly hasPassword: boolean;
  readonly hasKeyPassword: boolean;
  /** Derived by the host: every label other than dev, uat and stg. */
  readonly prodLike: boolean;
  readonly updatedAtMs: number;
}

export interface DbListVM {
  readonly connections: readonly DbConnectionVM[];
  /** True while the vault is locked: the host sent only id, name and scope. */
  readonly detailsWithheld: boolean;
}

/** What ParseConnectionURL read. It never holds the password; `pendingId` names the one the host keeps. */
export interface DbParsedUrlVM {
  readonly engine: DbEngineVM;
  readonly host: string;
  readonly port: number;
  readonly database: string;
  readonly user: string;
  /** Empty when the URL named no SSL mode. */
  readonly sslMode: DbSslModeVM | "";
  readonly passwordPresent: boolean;
  readonly pendingId: string;
}

export type DbStepName = "tunnel" | "tcp" | "ssl" | "auth" | "database" | "query";
export type DbStepStatusVM = "ok" | "failed";

export interface DbStepVM {
  readonly step: DbStepName;
  readonly status: DbStepStatusVM;
  /** The stable code of a failed step, such as `database.auth_failed`. */
  readonly errorCode: string;
  /** The SSH service's code when the tunnel step failed, such as `ssh.host_key_unknown`. */
  readonly tunnelErrorCode: string;
}

export interface DbTestResultVM {
  readonly ok: boolean;
  readonly failed: DbStepVM | null;
  /** Untrusted text from the server; render it through ServerText. */
  readonly serverVersion: string;
  /** Untrusted text from the server, already cleaned by the host: the password is replaced by a marker. */
  readonly serverMessage: string;
}

export type DbWarningCode = "permission_denied" | "not_visible" | "truncated" | "skipped_name" | "ddl_unsupported";

/** What a partial catalog read lacks. `schema` and `object` are display forms. */
export interface DbWarningVM {
  readonly code: DbWarningCode | string;
  readonly schema: string;
  readonly object: string;
}

export interface DbIdentVM {
  /** Exact; the key to send back. */
  readonly name: string;
  /** For showing: control and bidi characters are already escaped. */
  readonly display: string;
}

export interface DbSchemaVM {
  readonly name: DbIdentVM;
  readonly comment: string;
  readonly accessible: boolean;
}

export type DbObjectKindVM = "table" | "view" | "materialized_view" | "sequence" | "function" | "procedure";

export interface DbObjectVM {
  readonly name: DbIdentVM;
  readonly kind: DbObjectKindVM;
}

export interface DbSchemaListVM {
  readonly schemas: readonly DbSchemaVM[];
  readonly warnings: readonly DbWarningVM[];
  /** The database the server opened for the connection; empty when unknown. */
  readonly databaseName: string;
}

/** The databases a connection saved with none can open, sorted by name. */
export interface DbDatabaseListVM {
  readonly databases: readonly string[];
}

export interface DbObjectListVM {
  readonly objects: readonly DbObjectVM[];
  readonly warnings: readonly DbWarningVM[];
}

export type DbFailureKind =
  | "not_found"
  | "name_taken"
  | "invalid_connection"
  | "invalid_url"
  | "password_required"
  | "file_invalid"
  | "auth_failed"
  | "db_not_found"
  | "tls_failed"
  | "unreachable"
  | "tunnel_failed"
  | "vault_locked"
  | "unavailable"
  | "canceled"
  | "timeout"
  | "busy"
  | "warning_required"
  | "too_many_sessions"
  | "invalid_filter"
  | "session_gone"
  | "cursor_expired"
  | "too_large"
  | "failed";

/** A failed Database call. It carries a kind and the host's public code, never the host's free text. */
export class DbFailure extends Error {
  readonly kind: DbFailureKind;
  readonly code: string | undefined;
  /** For `warning_required`: why the host asks, from its fixed words (write, ddl, unknown, no_where, untrusted). */
  readonly reasons: readonly string[];
  constructor(kind: DbFailureKind, code?: string, reasons: readonly string[] = []) {
    super(kind);
    this.name = "DbFailure";
    this.kind = kind;
    this.code = code;
    this.reasons = reasons;
  }
}

const PUBLIC_CODES: Readonly<Record<string, DbFailureKind>> = {
  "database.not_found": "not_found",
  "database.name_taken": "name_taken",
  "database.invalid_connection": "invalid_connection",
  "database.invalid_url": "invalid_url",
  "database.password_required": "password_required",
  "database.file_invalid": "file_invalid",
  "database.auth_failed": "auth_failed",
  "database.db_not_found": "db_not_found",
  "database.tls_failed": "tls_failed",
  "database.timeout": "timeout",
  "database.tunnel_failed": "tunnel_failed",
  "database.unreachable": "unreachable",
  "database.invalid_filter": "invalid_filter",
  "database.session_not_found": "session_gone",
  "database.cursor_expired": "cursor_expired",
  "database.session_busy": "busy",
  "database.warning_required": "warning_required",
  "database.session_limit": "too_many_sessions",
  "database.sql_too_large": "too_large",
  "host.unavailable": "unavailable",
};

/** The Connect code tells a locked vault apart when the host sets no public code (FailedPrecondition). */
export function classifyDbError(error: unknown): DbFailure {
  if (error instanceof DbFailure) return error;
  const failure = ConnectError.from(error);
  const code = publicCodeOf(failure);
  const kind = code === undefined ? undefined : PUBLIC_CODES[code];
  if (kind === "warning_required") return new DbFailure(kind, code, failure.findDetails(ErrorDetailSchema)[0]?.warningReasons ?? []);
  if (kind) return new DbFailure(kind, code);
  switch (failure.code) {
    case Code.NotFound:
      return new DbFailure("not_found", code);
    case Code.FailedPrecondition:
      return new DbFailure("vault_locked", code);
    case Code.Canceled:
      return new DbFailure("canceled", code);
    case Code.DeadlineExceeded:
      return new DbFailure("timeout", code);
    case Code.Unavailable:
      return new DbFailure("unavailable", code);
    default:
      return new DbFailure("failed", code);
  }
}

/** The text a view shows for a failure; the host's own message is never used. */
/** `urlSchemes` are the schemes the app's engines read (for example `postgres`, `mysql`); the invalid-URL text lists them. */
export function dbFailureText(failure: DbFailure, urlSchemes: readonly string[] = []): string {
  switch (failure.kind) {
    case "not_found":
      return "This connection no longer exists.";
    case "name_taken":
      return "Another connection in this scope already uses that name.";
    case "invalid_connection":
      return "The host did not accept these settings. Check the host, port, user, files and environment label.";
    case "invalid_url":
      return urlSchemes.length === 0
        ? "That URL could not be read."
        : `That URL could not be read. Use ${urlSchemes.map((s) => `${s}://`).join(", ")} or a jdbc: form.`;
    case "password_required":
      return "This connection needs its password. Type it and try again.";
    case "file_invalid":
      return "A certificate or key file could not be read. Check the path and that it is a regular file under 1 MiB.";
    case "auth_failed":
      return "The server refused the user or the password.";
    case "db_not_found":
      return "The server has no database with that name.";
    case "tls_failed":
      return "The TLS handshake failed. Check the SSL mode and the certificate files.";
    case "unreachable":
      return "The server could not be reached.";
    case "tunnel_failed":
      return "The SSH tunnel could not be opened.";
    case "vault_locked":
      return "The vault is locked. Unlock it to manage database connections.";
    case "unavailable":
      return "The host is unreachable.";
    case "canceled":
      return "The request was canceled.";
    case "timeout":
      return "The host did not answer in time.";
    case "busy":
      return "Another request is still running.";
    case "warning_required":
      return "This statement needs your confirmation first.";
    case "too_many_sessions":
      return "This connection already has the most sessions it allows. Close a table or a query file that uses it.";
    case "invalid_filter":
      return "The filter must be one condition. A second statement is not allowed.";
    case "session_gone":
      return "This table's connection to the server was closed. Reload the table.";
    case "cursor_expired":
      return "These rows are no longer held by the server. Reload the table.";
    case "too_large":
      return "That is too large to send.";
    case "failed":
      return "The request failed.";
  }
}
