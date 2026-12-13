// Proto to view model for running SQL from a file (FUG-293). Nothing here keeps a message.

import { timestampMs } from "@bufbuild/protobuf/wkt";
import { type CompletionSnapshotResponse, DbObjectKind } from "../../gen/fugue/database/v1/database_pb";
import {
  type DbHistoryEntry,
  DbHistorySource,
  type DbResult,
  DbStatementKind,
  type DbTransactionState,
  type RunQueryResponse,
} from "../../gen/fugue/database/v1/query_pb";
import { resultFromProto } from "./databaseQueryMappers";
import type { CompletionVM, HistoryEntryVM, RunOutcomeVM, RunResultVM, StatementKindVM, TxStateVM } from "./databaseRunTypes";

const KIND: Readonly<Partial<Record<DbStatementKind, StatementKindVM>>> = {
  [DbStatementKind.READ]: "read",
  [DbStatementKind.WRITE]: "write",
  [DbStatementKind.DDL]: "ddl",
};

const OBJECT_KIND: Readonly<Partial<Record<DbObjectKind, string>>> = {
  [DbObjectKind.TABLE]: "table",
  [DbObjectKind.VIEW]: "view",
  [DbObjectKind.MATERIALIZED_VIEW]: "materialized_view",
  [DbObjectKind.SEQUENCE]: "sequence",
  [DbObjectKind.FUNCTION]: "function",
  [DbObjectKind.PROCEDURE]: "procedure",
};

/** The host counts offsets in UTF-8 bytes; the editor counts UTF-16 units. `at` converts one into the other for the text that was sent. */
export type OffsetMap = (byteOffset: number) => number;

function runResultFromProto(r: DbResult, at: OffsetMap): RunResultVM {
  return {
    ...resultFromProto(r),
    index: r.index,
    kind: KIND[r.kind] ?? "unknown",
    start: at(r.startOffset),
    end: at(r.endOffset),
    warnings: [...r.warnings],
    cut: r.cut,
    rowsAffected: r.hasRowsAffected ? Number(r.rowsAffected) : null,
    notices: [...r.notices],
  };
}

export const runFromProto = (res: RunQueryResponse, at: OffsetMap): RunOutcomeVM => ({
  queryId: res.queryId,
  results: res.results.map((r) => runResultFromProto(r, at)),
});

export const txFromProto = (s: DbTransactionState | undefined): TxStateVM => ({
  open: s?.open ?? false,
  failed: s?.failed ?? false,
  running: s?.running ?? false,
});

export const historyFromProto = (e: DbHistoryEntry): HistoryEntryVM => ({
  id: e.id,
  connectionId: e.connectionId,
  sql: e.sql,
  sqlTruncated: e.sqlTruncated,
  startedAtMs: e.startedAt ? timestampMs(e.startedAt) : 0,
  durationMs: Number(e.durationMs),
  rows: Number(e.rows),
  errorCode: e.errorCode,
  source: e.source === DbHistorySource.AGENT ? "agent" : "user",
  redacted: e.redacted,
});

export const completionFromProto = (r: CompletionSnapshotResponse): CompletionVM => ({
  truncated: r.truncated,
  schemas: r.schemas.map((s) => ({
    name: s.name?.name ?? "",
    tables: s.tables.map((t) => ({
      name: t.name?.name ?? "",
      kind: OBJECT_KIND[t.kind] ?? "table",
      columns: t.columns.map((c) => ({ name: c.name?.name ?? "", type: c.type })),
    })),
  })),
});
