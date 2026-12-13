// View models of the table workbench (FUG-292, fugue.database.v1 query and catalog calls). The proto messages stop at the mappers in
// databaseQueryActions.ts. Everything a cell, a column or an error carries came from a database server and is untrusted text: a view shows
// it through ServerText or visibleText and never as markup.

import type { DbIdentVM, DbObjectKindVM, DbWarningVM } from "./databaseTypes";

/** The type of a cell as the host classified it (DB-14). */
export type CellKind = "null" | "bool" | "int" | "big_int" | "decimal" | "float" | "text" | "binary" | "date" | "time" | "timestamp" | "json" | "other";

/**
 * One cell. `text` is the server's own text for every kind except null (""), and bool ("true" or "false"). A binary cell's text is the hex of
 * its first 64 bytes and `length` is its size in bytes; a text cell's `length` is its size in bytes before any cut.
 */
export interface CellVM {
  readonly kind: CellKind;
  readonly text: string;
  readonly length: number;
  /** The text is shorter than the cell: FetchCell reads it whole. */
  readonly truncated: boolean;
}

export interface ResultColumnVM {
  readonly name: string;
  readonly typeName: string;
  /** Unset when the server does not say. */
  readonly nullable: boolean | undefined;
  readonly sourceSchema: string;
  readonly sourceTable: string;
  readonly sourceColumn: string;
}

export interface StatementErrorVM {
  readonly code: string;
  readonly sqlState: string;
  /** Untrusted server text, cleaned by the host. */
  readonly message: string;
  readonly position: number;
}

/** One page of a result. Rows are never changed after they are built. */
export interface ResultVM {
  readonly columns: readonly ResultColumnVM[];
  readonly rows: readonly (readonly CellVM[])[];
  readonly hasMore: boolean;
  readonly durationMs: number;
  readonly error: StatementErrorVM | null;
}

export interface BrowseVM {
  readonly queryId: string;
  readonly result: ResultVM;
  /** The condition that ran: the user's filter, or the one the host built from a foreign key. */
  readonly appliedFilter: string;
  /** The MySQL session runs with NO_BACKSLASH_ESCAPES: a copied INSERT must not escape a backslash. */
  readonly noBackslashEscapes: boolean;
}

export interface CountVM {
  readonly rows: number;
  readonly error: StatementErrorVM | null;
}

/** A cell read whole. Text kinds are decoded; a binary cell is its hex. */
export interface FullCellVM {
  readonly kind: CellKind;
  readonly text: string;
  readonly length: number;
  /** Still cut: the cell is larger than the host serves (16 MiB). */
  readonly truncated: boolean;
}

export interface TableColumnVM {
  readonly name: DbIdentVM;
  readonly ordinal: number;
  readonly type: string;
  readonly nullable: boolean;
  readonly defaultExpression: string;
  readonly hasDefault: boolean;
  readonly generated: string;
  readonly comment: string;
  readonly sensitive: boolean;
}

export interface TableKeyVM {
  readonly name: string;
  readonly columns: readonly DbIdentVM[];
}

export interface TableIndexVM {
  readonly name: string;
  readonly method: string;
  readonly unique: boolean;
  readonly primary: boolean;
  readonly constraint: boolean;
  readonly columns: readonly string[];
  readonly definition: string;
}

export interface TableForeignKeyVM {
  readonly name: string;
  readonly outgoing: boolean;
  readonly schema: DbIdentVM;
  readonly table: DbIdentVM;
  readonly columns: readonly DbIdentVM[];
  readonly refSchema: DbIdentVM;
  readonly refTable: DbIdentVM;
  readonly refColumns: readonly DbIdentVM[];
  readonly onUpdate: string;
  readonly onDelete: string;
}

export interface TableDescriptionVM {
  readonly schema: DbIdentVM;
  readonly name: DbIdentVM;
  readonly kind: DbObjectKindVM;
  readonly comment: string;
  readonly columns: readonly TableColumnVM[];
  readonly primaryKey: TableKeyVM | null;
  readonly uniqueKeys: readonly TableKeyVM[];
  readonly indexes: readonly TableIndexVM[];
  readonly foreignKeys: readonly TableForeignKeyVM[];
  readonly referencedBy: readonly TableForeignKeyVM[];
  /** The server's estimate, or -1 when it has none. */
  readonly estimatedRows: number;
  readonly warnings: readonly DbWarningVM[];
}

export interface TableDdlVM {
  readonly ddl: string;
  readonly hasHiddenCharacters: boolean;
  readonly warnings: readonly DbWarningVM[];
}

/** What a browse asks for. The table is named by the catalog's exact names; the column is an index into the described columns. */
export interface BrowseRequest {
  readonly sessionId: string;
  readonly workspaceId: string;
  readonly schema: string;
  readonly table: string;
  /** The user's own SQL condition, as typed. Empty: none. */
  readonly filter: string;
  /** Index into the table's described columns; null: no sort. */
  readonly sortColumn: number | null;
  readonly sortDesc: boolean;
  readonly pageRows: number;
  /** Replaces `filter` with the condition the host builds from a foreign key's metadata and these values. */
  readonly fkJump?: FkJumpRequest | undefined;
}

export interface FkJumpRequest {
  readonly sourceSchema: string;
  readonly sourceTable: string;
  readonly foreignKey: string;
  /** The key columns' cells, in the key's column order. */
  readonly values: readonly CellVM[];
}
