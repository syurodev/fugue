// The calls of a database export (fugue.database.v1, FUG-306). A session is how an export reads; the file comes from the save
// dialog of the main process, which hands back a one-time token (`chooseFile`). ExportResult carries the token and never a path, so
// nothing here can name a file. Every failure is a kind and the host's public code, never the host's free text.

import type { Client } from "@connectrpc/connect";
import { Code, ConnectError } from "@connectrpc/connect";
import type { DatabaseService } from "../../gen/fugue/database/v1/database_pb";
import { DbExportFormat } from "../../gen/fugue/database/v1/query_pb";
import type { DatabaseExportBridge, ExportChooseRequest, ExportChooseResult, ExportFormat } from "../../shared/databaseExport";
import { publicCodeOf } from "../rpc/errorDetails";

export type ExportFailureKind =
  | "grant_invalid"
  | "exists"
  | "path_invalid"
  | "too_large"
  | "invalid"
  | "session_gone"
  | "busy"
  | "vault_locked"
  | "unreachable"
  | "timeout"
  | "no_dialog"
  | "canceled"
  | "unavailable"
  | "failed";

export class ExportFailure extends Error {
  readonly kind: ExportFailureKind;
  readonly code: string | undefined;
  constructor(kind: ExportFailureKind, code?: string) {
    super(kind);
    this.name = "ExportFailure";
    this.kind = kind;
    this.code = code;
  }
}

const BY_CODE: Readonly<Record<string, ExportFailureKind>> = {
  "database.export_grant_invalid": "grant_invalid",
  "database.export_exists": "exists",
  "database.export_path_invalid": "path_invalid",
  "database.export_too_large": "too_large",
  "database.export_invalid": "invalid",
  "database.sql_too_large": "too_large",
  "database.session_not_found": "session_gone",
  "database.session_busy": "busy",
  "database.unreachable": "unreachable",
  "database.timeout": "timeout",
  "host.unavailable": "unavailable",
};

export function classifyExportCode(code: string): ExportFailure {
  return new ExportFailure(BY_CODE[code] ?? "failed", code);
}

export function classifyExportError(error: unknown): ExportFailure {
  if (error instanceof ExportFailure) return error;
  const failure = ConnectError.from(error);
  const code = publicCodeOf(failure);
  const kind = code === undefined ? undefined : BY_CODE[code];
  if (kind) return new ExportFailure(kind, code);
  switch (failure.code) {
    case Code.Canceled:
      return new ExportFailure("canceled", code);
    case Code.FailedPrecondition:
      return new ExportFailure("vault_locked", code);
    case Code.Unavailable:
      return new ExportFailure("unavailable", code);
    case Code.DeadlineExceeded:
      return new ExportFailure("timeout", code);
    // The hostlink refuses a token its ledger does not hold (unknown, spent, expired or another window's) as permission denied.
    case Code.PermissionDenied:
      return new ExportFailure("grant_invalid", code);
    default:
      return new ExportFailure("failed", code);
  }
}

const FORMAT_TO_PROTO: Readonly<Record<ExportFormat, DbExportFormat>> = {
  csv: DbExportFormat.CSV,
  tsv: DbExportFormat.TSV,
  json: DbExportFormat.JSON,
  markdown: DbExportFormat.MARKDOWN,
  sql: DbExportFormat.SQL,
};

export interface ExportRun {
  readonly sessionId: string;
  readonly workspaceId: string;
  /** Exactly one read statement; it runs again on the session. */
  readonly sql: string;
  readonly format: ExportFormat;
  /** The grant of the file the save dialog chose. */
  readonly token: string;
  readonly overwrite: boolean;
  /** CSV and TSV only. */
  readonly omitHeader: boolean;
  /** The table an SQL INSERT export names. */
  readonly schema: string;
  readonly table: string;
}

export interface ExportDone {
  readonly rows: number;
  readonly bytes: number;
}

export interface DbExportActions {
  /** Whether the app can show the save dialog (it cannot in a browser preview). */
  readonly canChoose: boolean;
  /** Shows the save dialog and returns the grant of the file the user chose; never rejects. */
  chooseFile(request: ExportChooseRequest): Promise<ExportChooseResult>;
  openSession(connectionId: string, workspaceId: string): Promise<string>;
  closeSession(sessionId: string, workspaceId: string): Promise<void>;
  /** Streams the statement to the granted file. Aborting the signal cancels it on the host, which removes the partial file. */
  exportResult(run: ExportRun, signal?: AbortSignal): Promise<ExportDone>;
}

export function createDbExportActions(client: Client<typeof DatabaseService>, bridge: () => DatabaseExportBridge | undefined): DbExportActions {
  return {
    get canChoose() {
      return bridge() !== undefined;
    },
    async chooseFile(request) {
      const b = bridge();
      return b ? b.chooseFile(request) : { status: "refused" };
    },
    async openSession(connectionId, workspaceId) {
      try {
        return (await client.openSession({ connectionId, workspaceId })).sessionId;
      } catch (error) {
        throw classifyExportError(error);
      }
    },
    async closeSession(sessionId, workspaceId) {
      try {
        await client.closeSession({ sessionId, workspaceId });
      } catch (error) {
        throw classifyExportError(error);
      }
    },
    async exportResult(run, signal) {
      try {
        const res = await client.exportResult(
          {
            sessionId: run.sessionId,
            workspaceId: run.workspaceId,
            sql: run.sql,
            format: FORMAT_TO_PROTO[run.format],
            grantToken: run.token,
            overwrite: run.overwrite,
            omitHeader: run.omitHeader,
            schema: run.schema,
            table: run.table,
          },
          { signal },
        );
        return { rows: Number(res.rows), bytes: Number(res.bytes) };
      } catch (error) {
        throw classifyExportError(error);
      }
    },
  };
}
