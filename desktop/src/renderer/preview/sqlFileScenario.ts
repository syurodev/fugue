// `?session-preview=sql-file` (FUG-293): a `.sql` file open in the File slot, against a host that runs SQL the way the real one answers where the
// screens depend on it: a write on the prod connection is refused with database.warning_required and its reasons until the request carries the
// acknowledgment, BEGIN opens a transaction that COMMIT and ROLLBACK end, a statement that fails reports a position, a busy session says so.
// The page exposes `window.__sqlPreview` so a spec reads every request the screens sent (the SQL, whether it carried the acknowledgment) and
// plays a busy host.

import { create, type MessageInitShape } from "@bufbuild/protobuf";
import { timestampFromMs } from "@bufbuild/protobuf/wkt";
import { Code, ConnectError } from "@connectrpc/connect";
import {
  CompletionSnapshotResponseSchema,
  DbAuth,
  DbConnectionSchema,
  DbEngine,
  DbObjectKind,
  DbSaveMode,
  DbScopeKind,
  DbSslMode,
  ListConnectionsResponseSchema,
} from "../../gen/fugue/database/v1/database_pb";
import {
  CancelQueryResponseSchema,
  CloseSessionResponseSchema,
  CommitResponseSchema,
  DbHistorySource,
  DbResultSchema,
  DbStatementKind,
  DbValueKind,
  FetchCellResponseSchema,
  FetchPageResponseSchema,
  ListHistoryResponseSchema,
  OpenSessionResponseSchema,
  RollbackResponseSchema,
  RunQueryResponseSchema,
  TransactionStateResponseSchema,
} from "../../gen/fugue/database/v1/query_pb";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import { connectionColorHex } from "../modules/database/model/databaseLabels";
import { fileEditorScenario } from "./fileEditorScenario";
import type { PreviewScenario } from "./previewHost";

export const SQL_FILE = "queries/orders-1.sql";
const NOW = Date.parse("2026-12-13T09:30:00Z");

export const SQL_TEXT = [
  "-- Orders of the last week",
  "SELECT id, customer_id, status, total FROM orders WHERE status = 'open';",
  "",
  "SELECT id, name, email FROM customers ORDER BY name;",
  "",
  "UPDATE orders SET status = 'paid' WHERE id = 7;",
  "",
  "SELECT * FROM missing_table;",
].join("\n");

export interface SqlPreview {
  /** Every RunQuery the screens sent. */
  readonly runs: { readonly sql: string; readonly acknowledged: boolean; readonly session: string }[];
  readonly opened: string[];
  readonly closed: string[];
  commits: number;
  rollbacks: number;
  cancels: number;
  readonly historySearches: string[];
  /** While true the host answers RunQuery with database.session_busy and TransactionState with running. */
  busy: boolean;
}

declare global {
  interface Window {
    __sqlPreview?: SqlPreview;
  }
}

type V = MessageInitShape<typeof import("../../gen/fugue/database/v1/query_pb").DbValueSchema>;
const int = (n: number): V => ({ kind: DbValueKind.INT, intValue: BigInt(n) });
const text = (s: string): V => ({ kind: DbValueKind.TEXT, text: s, length: BigInt(s.length) });
const dec = (s: string): V => ({ kind: DbValueKind.DECIMAL, text: s, length: BigInt(s.length) });

const refuse = (code: Code, publicCode: string, reasons: string[] = []) =>
  new ConnectError("preview host refusal", code, undefined, [{ desc: ErrorDetailSchema, value: { code: publicCode, warningReasons: reasons } }]);

type ConnInit = MessageInitShape<typeof DbConnectionSchema> & { id: string; name: string };

const conn = (c: ConnInit) =>
  create(DbConnectionSchema, {
    engine: DbEngine.POSTGRES,
    port: 5432,
    auth: DbAuth.USER_PASSWORD,
    user: "app",
    saveMode: DbSaveMode.FOREVER,
    ssl: { mode: DbSslMode.REQUIRE },
    warnBeforeProdWrites: true,
    scopeKind: DbScopeKind.GLOBAL,
    hasPassword: true,
    createdAt: timestampFromMs(NOW - 86_400_000),
    updatedAt: timestampFromMs(NOW - 3_600_000),
    ...(c as Partial<ConnInit>),
  } as ConnInit);

const CONNECTIONS = [
  conn({
    id: "db-orders",
    name: "Orders (RDS)",
    host: "orders.example.internal",
    database: "orders",
    envLabel: "prod",
    prodLike: true,
    color: connectionColorHex("Red"),
    sshConfigId: "ssh-bastion",
  }),
  conn({
    id: "db-local",
    name: "Local scratch",
    host: "127.0.0.1",
    database: "scratch",
    envLabel: "dev",
    color: connectionColorHex("Green"),
    ssl: { mode: DbSslMode.DISABLE },
  }),
];

const ORDER_COLUMNS = [
  { name: "id", typeName: "int4" },
  { name: "customer_id", typeName: "int4" },
  { name: "status", typeName: "text" },
  { name: "total", typeName: "numeric(10,2)" },
];
const orderRow = (n: number): V[] => [int(n), int((n % 20) + 1), text(["open", "paid", "refunded"][n % 3] ?? "open"), dec((n * 12.5).toFixed(2))];

const CUSTOMER_COLUMNS = [
  { name: "id", typeName: "int4" },
  { name: "name", typeName: "text" },
  { name: "email", typeName: "text" },
];

const ident = (name: string) => ({ name, display: name });
const table = (name: string, columns: [string, string][]) => ({
  name: ident(name),
  kind: DbObjectKind.TABLE,
  columns: columns.map(([n, type]) => ({ name: ident(n), type })),
});

/** What a statement answers with, by what it says: enough for the scenes. */
function answer(sqlText: string, tx: { open: boolean; failed: boolean }) {
  const sql = sqlText.trim();
  const upper = sql.toUpperCase();
  const base = { startOffset: 0, endOffset: new TextEncoder().encode(sql).length, durationMs: 4n };
  if (upper.includes("MISSING_TABLE")) {
    const at = sql.toLowerCase().indexOf("missing_table") + 1;
    return {
      ...base,
      kind: DbStatementKind.READ,
      error: { errorCode: "database.query_failed", sqlState: "42P01", message: 'relation "missing_table" does not exist‮\u0007 (hidden)', position: at },
    };
  }
  if (upper.startsWith("BEGIN")) {
    tx.open = true;
    return { ...base, kind: DbStatementKind.UNKNOWN, hasRowsAffected: false };
  }
  if (upper.startsWith("COMMIT") || upper.startsWith("ROLLBACK")) {
    tx.open = false;
    return { ...base, kind: DbStatementKind.UNKNOWN };
  }
  if (/^(UPDATE|DELETE|INSERT)/.test(upper)) {
    return {
      ...base,
      kind: DbStatementKind.WRITE,
      rowsAffected: 1n,
      hasRowsAffected: true,
      warnings: upper.startsWith("UPDATE") && !upper.includes("WHERE") ? ["no_where"] : [],
    };
  }
  if (upper.includes("CUSTOMERS")) {
    return {
      ...base,
      kind: DbStatementKind.READ,
      columns: CUSTOMER_COLUMNS,
      rows: Array.from({ length: 20 }, (_, i) => ({ cells: [int(i + 1), text(`Customer ${i + 1}`), text(`customer${i + 1}@example.test`)] })),
      notices: upper.includes("NOTICE") ? ["relation notice <b>not markup</b> https://example.test/not-a-link"] : [],
    };
  }
  return {
    ...base,
    kind: DbStatementKind.READ,
    columns: ORDER_COLUMNS,
    rows: Array.from({ length: 40 }, (_, i) => ({ cells: orderRow(i + 1) })),
    hasMore: false,
  };
}

const HISTORY = [
  { id: "h1", sql: "SELECT count(*) FROM orders WHERE status = 'open'", agent: false, ms: 12, rows: 1, error: "" },
  { id: "h2", sql: "UPDATE orders SET status = 'paid' WHERE id = 7", agent: true, ms: 18, rows: 1, error: "" },
  { id: "h3", sql: "SELECT * FROM missing_table", agent: false, ms: 3, rows: 0, error: "database.query_failed" },
  { id: "h4", sql: "SELECT id, name FROM customers\nWHERE email LIKE '%@example.test'\nORDER BY name", agent: false, ms: 9, rows: 20, error: "" },
];

export function sqlFileScenario(): PreviewScenario {
  const base = fileEditorScenario();
  const preview: SqlPreview = { runs: [], opened: [], closed: [], commits: 0, rollbacks: 0, cancels: 0, historySearches: [], busy: false };
  const tx = { open: false, failed: false };
  let sequence = 0;
  /** The connection each open session belongs to. */
  const sessions = new Map<string, string>();
  const state = () => create(TransactionStateResponseSchema, { state: { open: tx.open, failed: tx.failed, running: preview.busy } }).state;
  (globalThis as unknown as { __sqlPreview: SqlPreview }).__sqlPreview = preview;
  const original = base.workspace?.readLocalFile;
  return {
    ...base,
    workspace: {
      ...base.workspace,
      readLocalFile: (req, ctx) => {
        if (req.path !== SQL_FILE) return original ? (original(req, ctx) as never) : (undefined as never);
        return {
          kind: "text",
          content: `${SQL_TEXT}\n`,
          totalLines: BigInt(SQL_TEXT.split("\n").length + 1),
          language: "sql",
          truncated: false,
          sizeBytes: BigInt(SQL_TEXT.length),
          resolvedPath: `/home/dev/fugue/desktop/${SQL_FILE}`,
          rootRelativePath: SQL_FILE,
        } as never;
      },
      readWorkspaceFile: (req, ctx) => {
        const read = base.workspace?.readWorkspaceFile;
        if (req.path !== SQL_FILE) return read ? (read(req, ctx) as never) : (undefined as never);
        return {
          content: SQL_TEXT,
          totalLines: BigInt(SQL_TEXT.split("\n").length),
          language: "sql",
          version: "sql-v1",
          lineEnding: "lf",
          finalNewline: true,
          size: BigInt(SQL_TEXT.length),
          mtimeNs: 1n,
        } as never;
      },
    },
    database: {
      listConnections: () => create(ListConnectionsResponseSchema, { connections: CONNECTIONS }),
      completionSnapshot: () =>
        create(CompletionSnapshotResponseSchema, {
          schemas: [
            {
              name: ident("public"),
              tables: [
                table("orders", [
                  ["id", "int4"],
                  ["customer_id", "int4"],
                  ["status", "text"],
                  ["total", "numeric"],
                  ["placed_at", "timestamptz"],
                ]),
                table("order_items", [
                  ["id", "int4"],
                  ["order_id", "int4"],
                  ["sku", "text"],
                ]),
                table("customers", [
                  ["id", "int4"],
                  ["name", "text"],
                  ["email", "text"],
                ]),
              ],
            },
            {
              name: ident("audit"),
              tables: [
                table("events", [
                  ["id", "int8"],
                  ["kind", "text"],
                ]),
              ],
            },
          ],
        }),
      openSession: (req) => {
        const id = `sess-${++sequence}`;
        sessions.set(id, req.connectionId);
        preview.opened.push(id);
        return create(OpenSessionResponseSchema, { sessionId: id });
      },
      closeSession: (req) => {
        sessions.delete(req.sessionId);
        preview.closed.push(req.sessionId);
        tx.open = false;
        return create(CloseSessionResponseSchema, {});
      },
      runQuery: (req) => {
        if (!sessions.has(req.sessionId)) throw refuse(Code.NotFound, "database.session_not_found");
        preview.runs.push({ sql: req.sql, acknowledged: req.acknowledgedWarning, session: req.sessionId });
        if (preview.busy) throw refuse(Code.FailedPrecondition, "database.session_busy");
        const writes = /^\s*(UPDATE|DELETE|INSERT|DROP|ALTER|CREATE|TRUNCATE)/i.test(req.sql);
        const owner = CONNECTIONS.find((c) => c.id === sessions.get(req.sessionId));
        if (writes && owner?.prodLike && owner.warnBeforeProdWrites && !req.acknowledgedWarning) {
          const reasons = /^\s*DROP/i.test(req.sql) ? ["ddl"] : /WHERE/i.test(req.sql) ? ["write"] : ["write", "no_where"];
          throw refuse(Code.FailedPrecondition, "database.warning_required", reasons);
        }
        return create(RunQueryResponseSchema, { queryId: `q-${++sequence}`, results: [create(DbResultSchema, answer(req.sql, tx))] });
      },
      cancelQuery: () => {
        preview.cancels++;
        return create(CancelQueryResponseSchema, { canceled: true });
      },
      transactionState: () => create(TransactionStateResponseSchema, { state: state() }),
      commit: () => {
        preview.commits++;
        tx.open = false;
        return create(CommitResponseSchema, { state: state() });
      },
      rollback: () => {
        preview.rollbacks++;
        tx.open = false;
        return create(RollbackResponseSchema, { state: state() });
      },
      fetchPage: () => create(FetchPageResponseSchema, { result: { rows: [], hasMore: false } }),
      fetchCell: () => create(FetchCellResponseSchema, { kind: DbValueKind.TEXT, data: new TextEncoder().encode("the whole value"), length: 15n }),
      listHistory: (req) => {
        preview.historySearches.push(req.search);
        const wanted = req.search.toLowerCase();
        return create(ListHistoryResponseSchema, {
          entries: HISTORY.filter((h) => wanted === "" || h.sql.toLowerCase().includes(wanted)).map((h, i) => ({
            id: h.id,
            connectionId: req.connectionId,
            sql: h.sql,
            startedAt: timestampFromMs(NOW - (i + 1) * 3_600_000),
            durationMs: BigInt(h.ms),
            rows: BigInt(h.rows),
            errorCode: h.error,
            source: h.agent ? DbHistorySource.AGENT : DbHistorySource.USER,
          })),
        });
      },
    },
  };
}
