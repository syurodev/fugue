// Proto to view model for the query calls of the table workbench (FUG-292). Nothing here keeps a message: a cell becomes plain text and a kind.

import {
  type DbForeignKey,
  type DbIdent,
  type DescribeTableResponse,
  DbObjectKind as ProtoKind,
  type TableDdlResponse,
} from "../../gen/fugue/database/v1/database_pb";
import {
  type DbResult,
  type DbResultColumn,
  type DbStatementError,
  type DbValue,
  DbValueKind,
  type FetchCellResponse,
} from "../../gen/fugue/database/v1/query_pb";
import type {
  CellKind,
  CellVM,
  FullCellVM,
  ResultColumnVM,
  ResultVM,
  StatementErrorVM,
  TableDdlVM,
  TableDescriptionVM,
  TableForeignKeyVM,
} from "./databaseQueryTypes";
import type { DbIdentVM, DbObjectKindVM, DbWarningVM } from "./databaseTypes";

const KIND_FROM: Readonly<Partial<Record<DbValueKind, CellKind>>> = {
  [DbValueKind.NULL]: "null",
  [DbValueKind.BOOL]: "bool",
  [DbValueKind.INT]: "int",
  [DbValueKind.BIG_INT]: "big_int",
  [DbValueKind.DECIMAL]: "decimal",
  [DbValueKind.FLOAT]: "float",
  [DbValueKind.TEXT]: "text",
  [DbValueKind.BINARY]: "binary",
  [DbValueKind.DATE]: "date",
  [DbValueKind.TIME]: "time",
  [DbValueKind.TIMESTAMP]: "timestamp",
  [DbValueKind.JSON]: "json",
  [DbValueKind.OTHER]: "other",
};

const KIND_TO: Readonly<Record<CellKind, DbValueKind>> = Object.fromEntries(Object.entries(KIND_FROM).map(([proto, kind]) => [kind, Number(proto)])) as Record<
  CellKind,
  DbValueKind
>;

const OBJECT_KIND: Readonly<Partial<Record<ProtoKind, DbObjectKindVM>>> = {
  [ProtoKind.TABLE]: "table",
  [ProtoKind.VIEW]: "view",
  [ProtoKind.MATERIALIZED_VIEW]: "materialized_view",
  [ProtoKind.SEQUENCE]: "sequence",
  [ProtoKind.FUNCTION]: "function",
  [ProtoKind.PROCEDURE]: "procedure",
};

export function cellFromProto(v: DbValue): CellVM {
  const kind = KIND_FROM[v.kind] ?? "other";
  let text = v.text;
  if (kind === "null") text = "";
  else if (kind === "bool") text = v.boolValue ? "true" : "false";
  else if (kind === "int") text = v.intValue.toString();
  return { kind, text, length: Number(v.length), truncated: v.truncated };
}

/** The cell as a request value (a foreign key's key): the kind and what the host needs to build a literal. */
export function cellToProto(c: CellVM): Pick<DbValue, "kind" | "boolValue" | "intValue" | "text" | "length" | "truncated"> {
  return {
    kind: KIND_TO[c.kind],
    boolValue: c.kind === "bool" && c.text === "true",
    intValue: c.kind === "int" ? BigInt(c.text) : 0n,
    text: c.kind === "int" || c.kind === "bool" || c.kind === "null" ? "" : c.text,
    length: BigInt(c.length),
    truncated: c.truncated,
  };
}

const columnFromProto = (c: DbResultColumn): ResultColumnVM => ({
  name: c.name,
  typeName: c.typeName,
  nullable: c.nullable,
  sourceSchema: c.sourceSchema,
  sourceTable: c.sourceTable,
  sourceColumn: c.sourceColumn,
});

export const statementErrorFromProto = (e: DbStatementError | undefined): StatementErrorVM | null =>
  e ? { code: e.errorCode, sqlState: e.sqlState, message: e.message, position: e.position } : null;

export function resultFromProto(r: DbResult | undefined): ResultVM {
  if (!r) return { columns: [], rows: [], hasMore: false, durationMs: 0, error: null };
  return {
    columns: r.columns.map(columnFromProto),
    rows: r.rows.map((row) => row.cells.map(cellFromProto)),
    hasMore: r.hasMore,
    durationMs: Number(r.durationMs),
    error: statementErrorFromProto(r.error),
  };
}

const HEX = "0123456789abcdef";
function hexOf(bytes: Uint8Array): string {
  let out = "";
  for (const b of bytes) out += HEX.charAt(b >> 4) + HEX.charAt(b & 15);
  return out;
}

export function fullCellFromProto(r: FetchCellResponse): FullCellVM {
  const kind = KIND_FROM[r.kind] ?? "other";
  const text = kind === "binary" ? hexOf(r.data) : new TextDecoder("utf-8", { fatal: false }).decode(r.data);
  return { kind, text, length: Number(r.length), truncated: r.truncated };
}

const ident = (i: DbIdent | undefined): DbIdentVM => ({ name: i?.name ?? "", display: i?.display ?? i?.name ?? "" });

const foreignKeyFromProto = (k: DbForeignKey): TableForeignKeyVM => ({
  name: k.name,
  outgoing: k.outgoing,
  schema: ident(k.schema),
  table: ident(k.table),
  columns: k.columns.map(ident),
  refSchema: ident(k.refSchema),
  refTable: ident(k.refTable),
  refColumns: k.refColumns.map(ident),
  onUpdate: k.onUpdate,
  onDelete: k.onDelete,
});

export function tableFromProto(r: DescribeTableResponse, warnings: readonly DbWarningVM[]): TableDescriptionVM {
  return {
    schema: ident(r.schema),
    name: ident(r.name),
    kind: OBJECT_KIND[r.kind] ?? "table",
    comment: r.comment,
    columns: r.columns.map((c) => ({
      name: ident(c.name),
      ordinal: c.ordinal,
      type: c.type,
      nullable: c.nullable,
      defaultExpression: c.defaultExpression,
      hasDefault: c.hasDefault,
      generated: c.generated,
      comment: c.comment,
      sensitive: c.sensitive,
    })),
    primaryKey: r.primaryKey ? { name: r.primaryKey.name, columns: r.primaryKey.columns.map(ident) } : null,
    uniqueKeys: r.uniqueKeys.map((k) => ({ name: k.name, columns: k.columns.map(ident) })),
    indexes: r.indexes.map((i) => ({
      name: i.name,
      method: i.method,
      unique: i.unique,
      primary: i.primary,
      constraint: i.constraint,
      columns: i.columns,
      definition: i.definition,
    })),
    foreignKeys: r.foreignKeys.map(foreignKeyFromProto),
    referencedBy: r.referencedBy.map(foreignKeyFromProto),
    estimatedRows: Number(r.estimatedRows),
    warnings,
  };
}

export const ddlFromProto = (r: TableDdlResponse, warnings: readonly DbWarningVM[]): TableDdlVM => ({
  ddl: r.ddl,
  hasHiddenCharacters: r.hasHiddenCharacters,
  warnings,
});
