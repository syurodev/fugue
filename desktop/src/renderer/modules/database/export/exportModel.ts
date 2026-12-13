// The model of the database export sheet (FUG-306): what is exported, the statement behind a table, the options each format takes, and
// the states the sheet moves through. Pure, so the flow and its texts are tested without a screen.

import type { DbEngineVM, ExportFailureKind, ExportFormat } from "../../../data";

/** What the sheet exports. A grid passes its session and statement; the tree passes a table and the sheet reads it through a session of its own. */
export interface ExportTarget {
  readonly workspaceId: string;
  /** Shown in the title: the table's name or "Query result". */
  readonly name: string;
  readonly engine: DbEngineVM;
  readonly source: { readonly kind: "session"; readonly sessionId: string; readonly sql: string } | { readonly kind: "table"; readonly connectionId: string };
  /** The table an SQL INSERT file names; empty when the result is not one table's rows, which turns the format off. */
  readonly schema: string;
  readonly table: string;
}

export interface ExportOptions {
  readonly format: ExportFormat;
  /** CSV and TSV only. */
  readonly header: boolean;
}

export const DEFAULT_EXPORT_OPTIONS: ExportOptions = { format: "csv", header: true };

export const takesHeaderOption = (format: ExportFormat): boolean => format === "csv" || format === "tsv";

/** The options as the host takes them: a format that has no header option never sends one. */
export const omitHeader = (o: ExportOptions): boolean => takesHeaderOption(o.format) && !o.header;

export function quoteIdent(engine: DbEngineVM, name: string): string {
  switch (engine) {
    case "mysql":
      return `\`${name.replaceAll("`", "``")}\``;
    case "postgres":
      return `"${name.replaceAll('"', '""')}"`;
  }
}

/** The whole table, as one read statement the host runs again on the session. */
export function tableSelectSql(engine: DbEngineVM, schema: string, table: string): string {
  const from = schema === "" ? quoteIdent(engine, table) : `${quoteIdent(engine, schema)}.${quoteIdent(engine, table)}`;
  return `SELECT * FROM ${from}`;
}

export function exportStatement(target: ExportTarget): string {
  return target.source.kind === "session" ? target.source.sql : tableSelectSql(target.engine, target.schema, target.table);
}

export function formatAvailable(target: ExportTarget, format: ExportFormat): boolean {
  return format !== "sql" || target.table !== "";
}

export interface GrantView {
  readonly token: string;
  readonly fileName: string;
  readonly exists: boolean;
  readonly expiresAtMs: number;
}

export type ExportState =
  | { readonly phase: "options"; readonly error: ExportFailureKind | null }
  | { readonly phase: "choosing" }
  /** The dialog chose a file that exists: the user confirms replacing it. */
  | { readonly phase: "confirm"; readonly grant: GrantView; readonly replace: boolean }
  | { readonly phase: "running"; readonly fileName: string }
  | { readonly phase: "done"; readonly fileName: string; readonly rows: number; readonly bytes: number };

export const INITIAL_EXPORT_STATE: ExportState = { phase: "options", error: null };

export type ExportEvent =
  | { readonly type: "choose" }
  | { readonly type: "canceled" }
  | { readonly type: "granted"; readonly grant: GrantView }
  | { readonly type: "replace"; readonly replace: boolean }
  | { readonly type: "start"; readonly fileName: string }
  | { readonly type: "finished"; readonly rows: number; readonly bytes: number }
  | { readonly type: "failed"; readonly kind: ExportFailureKind }
  | { readonly type: "reset" };

export function exportReducer(state: ExportState, event: ExportEvent): ExportState {
  switch (event.type) {
    case "choose":
      return state.phase === "options" ? { phase: "choosing" } : state;
    case "canceled":
      return { phase: "options", error: null };
    case "granted":
      return state.phase === "choosing" ? { phase: "confirm", grant: event.grant, replace: false } : state;
    case "replace":
      return state.phase === "confirm" ? { ...state, replace: event.replace } : state;
    case "start":
      return state.phase === "confirm" ? { phase: "running", fileName: event.fileName } : state;
    case "finished":
      return state.phase === "running" ? { phase: "done", fileName: state.fileName, rows: event.rows, bytes: event.bytes } : state;
    case "failed":
      return { phase: "options", error: event.kind };
    case "reset":
      return INITIAL_EXPORT_STATE;
  }
}

/** Whether the confirm step needs the user's yes before the export starts: only a file that exists does. */
export const needsReplaceConfirmation = (grant: GrantView): boolean => grant.exists;

/** A refusal in words the user can act on. The host's own text is never shown. */
export function exportFailureText(kind: ExportFailureKind): string {
  switch (kind) {
    case "grant_invalid":
      return "The chosen file is no longer valid. Choose the file again.";
    case "exists":
      return "A file with that name already exists. Choose the file again and confirm replacing it.";
    case "path_invalid":
      return "That location cannot be written. Choose a regular file in a folder you can write to.";
    case "too_large":
      return "The result is too large to export: a file is limited to 4 GiB and a cell to 16 MiB.";
    case "invalid":
      return "This result cannot be exported in that format.";
    case "session_gone":
      return "The database session ended. Open the table again and retry.";
    case "busy":
      return "The session is busy with another statement. Try again when it finishes.";
    case "vault_locked":
      return "The vault is locked. Unlock it and try again.";
    case "unreachable":
      return "The database server cannot be reached.";
    case "timeout":
      return "The database server did not answer in time.";
    case "no_dialog":
      return "Saving a file needs the desktop app.";
    case "canceled":
      return "The export was canceled. No file was written.";
    case "unavailable":
      return "The Fugue host is not available. Try again in a moment.";
    case "failed":
      return "The export failed. No file was written.";
  }
}

export function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KiB", "MiB", "GiB"];
  let value = bytes / 1024;
  let i = 0;
  while (value >= 1024 && i < units.length - 1) {
    value /= 1024;
    i++;
  }
  return `${value.toFixed(value >= 100 ? 0 : 1)} ${units[i]}`;
}
