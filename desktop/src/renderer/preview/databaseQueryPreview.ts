// The table workbench's side of the in-memory Database host (FUG-292): the structure of three tables, a session per tab, the browse with a
// filter, a sort and a foreign key jump, paging, cut cells, the exact count and its cancel. It behaves like the real host where the screens
// depend on it: a filter with a second statement is refused with database.invalid_filter, a sort index outside the columns is refused, a foreign
// key jump is built from the key's metadata, a cut cell is read whole with FetchCell, and the 50,001st row is the host's cap.
// A spec reads what the screens sent from `window.__databaseQueryRecorded`.

import { create, type MessageInitShape } from "@bufbuild/protobuf";
import { Code, ConnectError, type ServiceImpl } from "@connectrpc/connect";
import { type DatabaseService, DbObjectKind, DescribeTableResponseSchema, TableDdlResponseSchema } from "../../gen/fugue/database/v1/database_pb";
import {
  BrowseTableResponseSchema,
  CancelQueryResponseSchema,
  CloseSessionResponseSchema,
  CountRowsResponseSchema,
  DbResultSchema,
  type DbValue,
  DbValueKind,
  FetchCellResponseSchema,
  FetchPageResponseSchema,
  OpenSessionResponseSchema,
} from "../../gen/fugue/database/v1/query_pb";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";

export interface QueryPreviewRecord {
  readonly opened: string[];
  readonly closed: string[];
  readonly browses: { table: string; filter: string; sortIndex: number | null; sortDesc: boolean; fk: string; fkValues: string[] }[];
  readonly pages: { queryId: string; rows: number }[];
  readonly cells: { row: number; column: number }[];
  readonly counts: { table: string; filter: string }[];
  canceledCounts: number;
}

type V = MessageInitShape<typeof import("../../gen/fugue/database/v1/query_pb").DbValueSchema>;
const NULL: V = { kind: DbValueKind.NULL };
const int = (n: number): V => ({ kind: DbValueKind.INT, intValue: BigInt(n) });
const text = (s: string): V => ({ kind: DbValueKind.TEXT, text: s, length: BigInt(new TextEncoder().encode(s).length) });
const dec = (s: string): V => ({ kind: DbValueKind.DECIMAL, text: s, length: BigInt(s.length) });
const ts = (s: string): V => ({ kind: DbValueKind.TIMESTAMP, text: s, length: BigInt(s.length) });
const json = (s: string): V => ({ kind: DbValueKind.JSON, text: s, length: BigInt(s.length) });

interface Col {
  readonly name: string;
  readonly type: string;
  readonly nullable?: boolean;
}
interface Fk {
  readonly name: string;
  readonly column: string;
  readonly refTable: string;
  readonly refColumn: string;
}
interface Spec {
  readonly columns: readonly Col[];
  readonly rows: number;
  readonly row: (i: number) => V[];
  readonly fks: readonly Fk[];
  readonly referencedBy?: Fk & { readonly table: string };
  readonly ddl: string;
  readonly estimate: number;
}

const LONG = `${"The quick brown fox jumps over the lazy dog. ".repeat(40)}`;
const HEX = "deadbeef".repeat(8);

const ordersRow = (i: number): V[] => {
  const n = i + 1;
  const note: V =
    n % 5 === 0
      ? NULL
      : n % 7 === 0
        ? text("")
        : n === 3
          ? text("evil‮text\nnext line")
          : n === 4
            ? { ...text(LONG.slice(0, 180)), truncated: true, length: 120_000n }
            : text(`Customer note ${n}`);
  return [
    int(n),
    n % 17 === 0 ? NULL : int((n % 20) + 1),
    text(["open", "paid", "refunded"][n % 3] ?? "open"),
    dec((n * 12.5).toFixed(2)),
    ts(`2026-12-${String((n % 28) + 1).padStart(2, "0")} 09:30:00+00`),
    { kind: DbValueKind.BOOL, boolValue: n % 2 === 0 },
    note,
    json(`{"sku":"A-${n}","qty":${(n % 4) + 1},"tags":["gift","fragile"],"big":12345678901234567890,"nested":{"ok":true,"note":null}}`),
    { kind: DbValueKind.BINARY, text: HEX, length: 2048n, truncated: false },
  ];
};

const SPECS: Readonly<Record<string, Spec>> = {
  orders: {
    columns: [
      { name: "id", type: "int4", nullable: false },
      { name: "customer_id", type: "int4" },
      { name: "status", type: "text", nullable: false },
      { name: "total", type: "numeric(10,2)" },
      { name: "placed_at", type: "timestamptz" },
      { name: "paid", type: "bool" },
      { name: "note", type: "text" },
      { name: "payload", type: "jsonb" },
      { name: "receipt", type: "bytea" },
    ],
    rows: 120,
    row: ordersRow,
    fks: [{ name: "orders_customer_fk", column: "customer_id", refTable: "customers", refColumn: "id" }],
    referencedBy: { name: "order_items_order_fk", column: "order_id", refTable: "orders", refColumn: "id", table: "order_items" },
    ddl: "CREATE TABLE public.orders (\n  id integer NOT NULL,\n  customer_id integer,\n  status text NOT NULL,\n  total numeric(10,2),\n  placed_at timestamp with time zone,\n  paid boolean,\n  note text,\n  payload jsonb,\n  receipt bytea,\n  CONSTRAINT orders_pkey PRIMARY KEY (id),\n  CONSTRAINT orders_customer_fk FOREIGN KEY (customer_id) REFERENCES public.customers (id)\n);\nCREATE INDEX orders_status_idx ON public.orders USING btree (status);",
    estimate: 120,
  },
  customers: {
    columns: [
      { name: "id", type: "int4", nullable: false },
      { name: "name", type: "text", nullable: false },
      { name: "email", type: "text" },
    ],
    rows: 20,
    row: (i) => [int(i + 1), text(`Customer ${i + 1}`), text(`customer${i + 1}@example.test`)],
    fks: [],
    ddl: "CREATE TABLE public.customers (\n  id integer NOT NULL,\n  name text NOT NULL,\n  email text,\n  CONSTRAINT customers_pkey PRIMARY KEY (id)\n);",
    estimate: 20,
  },
  order_items: {
    columns: Array.from({ length: 30 }, (_, j) => ({
      name: `col_${String(j).padStart(2, "0")}`,
      type: j % 3 === 0 ? "int4" : j % 3 === 1 ? "text" : "numeric(12,4)",
    })),
    rows: 80_000,
    row: (i) =>
      Array.from({ length: 30 }, (_, j) => (j % 3 === 0 ? int(i * 31 + j) : j % 3 === 1 ? text(`item ${i} / field ${j}`) : dec(((i * 7 + j) / 3).toFixed(4)))),
    fks: [],
    ddl: "CREATE TABLE public.order_items (\n  -- 30 columns\n);",
    estimate: 80_000,
  },
};

const ident = (name: string) => ({ name, display: name });
const refuse = (code: Code, publicCode: string) =>
  new ConnectError("preview host refusal", code, undefined, [{ desc: ErrorDetailSchema, value: { code: publicCode } }]);

/** The host's own rule: a filter may not hold a second statement. */
const oneStatement = (filter: string) => !/;\s*\S/.test(filter.replace(/'(?:[^']|'')*'/g, ""));

type Matcher = (row: V[], cols: readonly Col[]) => boolean;
/** `column op value` with =, >, <, >=, <= and a quoted or numeric value: enough for the scenes; anything else keeps every row. */
function matcherOf(filter: string): Matcher {
  const m = /^\s*"?(\w+)"?\s*(>=|<=|=|>|<)\s*(?:'((?:[^']|'')*)'|(-?\d+(?:\.\d+)?))\s*$/.exec(filter.replace(/\s*--.*$/, ""));
  if (!m) return () => true;
  const [, name = "", op = "=", quoted, number] = m;
  return (row, cols) => {
    const at = cols.findIndex((c) => c.name === name);
    const cell = row[at];
    if (!cell) return false;
    const mine = cell.kind === DbValueKind.INT ? Number(cell.intValue) : cell.kind === DbValueKind.NULL ? Number.NaN : Number(cell.text ?? Number.NaN);
    const textOf = cell.kind === DbValueKind.INT ? String(cell.intValue) : (cell.text ?? "");
    const want = number !== undefined ? Number(number) : (quoted ?? "").replaceAll("''", "'");
    if (typeof want === "number")
      return op === "=" ? mine === want : op === ">" ? mine > want : op === "<" ? mine < want : op === ">=" ? mine >= want : mine <= want;
    return op === "=" && textOf === want;
  };
}

function sorted(rows: V[][], at: number, desc: boolean): V[][] {
  const key = (r: V[]) => {
    const c = r[at];
    if (!c || c.kind === DbValueKind.NULL) return Number.NEGATIVE_INFINITY;
    if (c.kind === DbValueKind.INT) return Number(c.intValue);
    return c.kind === DbValueKind.DECIMAL ? Number(c.text) : (c.text ?? "");
  };
  return [...rows].sort((a, b) => {
    const [x, y] = [key(a), key(b)];
    const order = x < y ? -1 : x > y ? 1 : 0;
    return desc ? -order : order;
  });
}

export function queryServiceHandlers(): Pick<
  ServiceImpl<typeof DatabaseService>,
  "describeTable" | "tableDdl" | "openSession" | "closeSession" | "browseTable" | "countRows" | "fetchPage" | "fetchCell" | "cancelQuery"
> {
  const record: QueryPreviewRecord = { opened: [], closed: [], browses: [], pages: [], cells: [], counts: [], canceledCounts: 0 };
  (globalThis as unknown as { __databaseQueryRecorded: QueryPreviewRecord }).__databaseQueryRecorded = record;
  const sessions = new Set<string>();
  // A browse with no filter and no sort reads the generator row by row, so the page holds the table and the fake host holds none of it.
  const queries = new Map<string, { rowAt: (i: number) => V[]; total: number; at: number; cols: readonly Col[] }>();
  let sequence = 0;
  const spec = (table: string) =>
    SPECS[table] ??
    (() => {
      throw refuse(Code.NotFound, "database.not_found");
    })();
  const needSession = (id: string) => {
    if (!sessions.has(id)) throw refuse(Code.NotFound, "database.session_not_found");
  };
  const resultOf = (cols: readonly Col[], q: { rowAt: (i: number) => V[]; total: number }, from: number, count: number) => {
    const page = Array.from({ length: Math.max(0, Math.min(count, q.total - from)) }, (_, k) => q.rowAt(from + k));
    return create(DbResultSchema, {
      columns: cols.map((c) => ({ name: c.name, typeName: c.type })),
      rows: page.map((cells) => ({ cells })),
      hasMore: from + count < q.total,
    });
  };
  return {
    describeTable: (req) => {
      const s = spec(req.table);
      const pk = s.columns[0];
      return create(DescribeTableResponseSchema, {
        schema: ident(req.schema),
        name: ident(req.table),
        kind: DbObjectKind.TABLE,
        comment: req.table === "orders" ? "Customer orders" : "",
        columns: s.columns.map((c, i) => ({
          name: ident(c.name),
          ordinal: i + 1,
          type: c.type,
          nullable: c.nullable ?? true,
          hasDefault: c.name === "status",
          defaultExpression: c.name === "status" ? "'open'::text" : "",
          comment: c.name === "total" ? "Order total in the shop currency" : "",
          sensitive: c.name === "receipt",
        })),
        primaryKey: pk ? { name: `${req.table}_pkey`, columns: [ident(pk.name)] } : undefined,
        indexes: [
          { name: `${req.table}_pkey`, method: "btree", unique: true, primary: true, constraint: true, columns: [pk?.name ?? "id"] },
          ...(req.table === "orders" ? [{ name: "orders_status_idx", method: "btree", columns: ["status", "placed_at"] }] : []),
        ],
        foreignKeys: s.fks.map((k) => ({
          name: k.name,
          outgoing: true,
          schema: ident(req.schema),
          table: ident(req.table),
          columns: [ident(k.column)],
          refSchema: ident(req.schema),
          refTable: ident(k.refTable),
          refColumns: [ident(k.refColumn)],
          onUpdate: "NO ACTION",
          onDelete: "CASCADE",
        })),
        referencedBy: s.referencedBy
          ? [
              {
                name: s.referencedBy.name,
                outgoing: false,
                schema: ident(req.schema),
                table: ident(s.referencedBy.table),
                columns: [ident(s.referencedBy.column)],
                refSchema: ident(req.schema),
                refTable: ident(req.table),
                refColumns: [ident(s.referencedBy.refColumn)],
              },
            ]
          : [],
        estimatedRows: BigInt(s.estimate),
      });
    },
    tableDdl: (req) => create(TableDdlResponseSchema, { ddl: spec(req.table).ddl }),
    openSession: () => {
      const id = `sess-${++sequence}`;
      sessions.add(id);
      record.opened.push(id);
      return create(OpenSessionResponseSchema, { sessionId: id });
    },
    closeSession: (req) => {
      sessions.delete(req.sessionId);
      record.closed.push(req.sessionId);
      return create(CloseSessionResponseSchema, {});
    },
    browseTable: (req) => {
      needSession(req.sessionId);
      const s = spec(req.table);
      if (req.sortColumnIndex !== undefined && req.sortColumnIndex >= s.columns.length) throw refuse(Code.InvalidArgument, "invalid_argument");
      let filter = req.filter;
      if (req.fkJump) {
        const key = spec(req.fkJump.sourceTable).fks.find((k) => k.name === req.fkJump?.foreignKey);
        if (!key || key.refTable !== req.table || req.fkJump.values.length !== 1) throw refuse(Code.InvalidArgument, "invalid_argument");
        const value = req.fkJump.values[0] as DbValue;
        filter = `"${key.refColumn}" = ${value.kind === DbValueKind.INT ? value.intValue : `'${value.text.replaceAll("'", "''")}'`}`;
      }
      if (!oneStatement(filter)) throw refuse(Code.InvalidArgument, "database.invalid_filter");
      record.browses.push({
        table: req.table,
        filter,
        sortIndex: req.sortColumnIndex ?? null,
        sortDesc: req.sortDesc,
        fk: req.fkJump?.foreignKey ?? "",
        fkValues: req.fkJump?.values.map((v) => (v.kind === DbValueKind.INT ? String(v.intValue) : v.text)) ?? [],
      });
      let q: { rowAt: (i: number) => V[]; total: number };
      if (filter === "" && req.sortColumnIndex === undefined) {
        // The host reads at most 50,001 rows of a table.
        q = { rowAt: s.row, total: Math.min(s.rows, 50_001) };
      } else {
        const match = matcherOf(filter);
        let rows: V[][] = [];
        for (let i = 0; i < s.rows && rows.length < 50_001; i++) {
          const row = s.row(i);
          if (match(row, s.columns)) rows.push(row);
        }
        if (req.sortColumnIndex !== undefined) rows = sorted(rows, req.sortColumnIndex, req.sortDesc);
        q = { rowAt: (i) => rows[i] as V[], total: rows.length };
      }
      const queryId = `q-${++sequence}`;
      const count = req.pageRows === 0 ? 500 : req.pageRows;
      queries.set(queryId, { ...q, at: count, cols: s.columns });
      return create(BrowseTableResponseSchema, { queryId, result: resultOf(s.columns, q, 0, count), appliedFilter: filter });
    },
    fetchPage: (req) => {
      needSession(req.sessionId);
      const q = queries.get(req.queryId);
      if (!q) throw refuse(Code.NotFound, "database.cursor_expired");
      const count = req.pageRows === 0 ? 500 : req.pageRows;
      const from = q.at;
      q.at += count;
      record.pages.push({ queryId: req.queryId, rows: Math.max(0, Math.min(count, q.total - from)) });
      return create(FetchPageResponseSchema, { result: resultOf(q.cols, q, from, count) });
    },
    fetchCell: (req) => {
      needSession(req.sessionId);
      record.cells.push({ row: Number(req.row), column: req.column });
      return create(FetchCellResponseSchema, { kind: DbValueKind.TEXT, data: new TextEncoder().encode(LONG.repeat(60)), length: 120_000n });
    },
    countRows: async (req, ctx) => {
      needSession(req.sessionId);
      record.counts.push({ table: req.table, filter: req.filter });
      if (req.filter.includes("slow")) {
        await new Promise<void>((resolve) => (ctx.signal.aborted ? resolve() : ctx.signal.addEventListener("abort", () => resolve(), { once: true })));
        record.canceledCounts += 1;
        return create(CountRowsResponseSchema, { error: { errorCode: "canceled" } });
      }
      const s = spec(req.table);
      const match = matcherOf(req.filter);
      let n = 0;
      for (let i = 0; i < s.rows; i++) if (match(s.row(i), s.columns)) n++;
      return create(CountRowsResponseSchema, { rows: BigInt(n) });
    },
    cancelQuery: () => create(CancelQueryResponseSchema, { canceled: false }),
  };
}
