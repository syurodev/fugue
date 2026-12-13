import { create } from "@bufbuild/protobuf";
import { Code, ConnectError, createClient, createRouterTransport } from "@connectrpc/connect";
import { describe, expect, it } from "vitest";
import { DatabaseService } from "../../gen/fugue/database/v1/database_pb";
import {
  type BrowseTableRequest,
  BrowseTableResponseSchema,
  CancelQueryResponseSchema,
  CountRowsResponseSchema,
  DbResultSchema,
  DbValueKind,
  FetchCellResponseSchema,
  FetchPageResponseSchema,
} from "../../gen/fugue/database/v1/query_pb";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import { createDatabaseQueryActions } from "./databaseQueryActions";
import { DbFailure } from "./databaseTypes";

const v = (kind: DbValueKind, rest: object = {}) => ({ kind, boolValue: false, intValue: 0n, text: "", length: 0n, truncated: false, ...rest });

describe("table workbench calls (FUG-292)", () => {
  it("maps a result's cells: NULL, an empty string, integers beyond a double, binary and a cut value", async () => {
    const transport = createRouterTransport(({ service }) => {
      service(DatabaseService, {
        browseTable: () =>
          create(BrowseTableResponseSchema, {
            queryId: "q1",
            appliedFilter: "id > 1",
            result: create(DbResultSchema, {
              columns: [{ name: "a" }, { name: "b", nullable: false }],
              rows: [
                { cells: [v(DbValueKind.NULL), v(DbValueKind.TEXT, { text: "" })] },
                { cells: [v(DbValueKind.INT, { intValue: 9_007_199_254_740_991n }), v(DbValueKind.BOOL, { boolValue: true })] },
                { cells: [v(DbValueKind.BIG_INT, { text: "9007199254740993" }), v(DbValueKind.BINARY, { text: "deadbeef", length: 100n, truncated: true })] },
              ],
              hasMore: true,
            }),
          }),
      });
    });
    const actions = createDatabaseQueryActions(createClient(DatabaseService, transport));
    const out = await actions.browse({
      sessionId: "s",
      workspaceId: "w",
      schema: "public",
      table: "t",
      filter: "",
      sortColumn: null,
      sortDesc: false,
      pageRows: 500,
    });
    expect(out.queryId).toBe("q1");
    expect(out.appliedFilter).toBe("id > 1");
    expect(out.result.hasMore).toBe(true);
    expect(out.result.columns.map((c) => [c.name, c.nullable])).toEqual([
      ["a", undefined],
      ["b", false],
    ]);
    expect(out.result.rows[0]).toEqual([
      { kind: "null", text: "", length: 0, truncated: false },
      { kind: "text", text: "", length: 0, truncated: false },
    ]);
    expect(out.result.rows[1]?.[0]).toMatchObject({ kind: "int", text: "9007199254740991" });
    expect(out.result.rows[1]?.[1]).toMatchObject({ kind: "bool", text: "true" });
    expect(out.result.rows[2]?.[0]).toMatchObject({ kind: "big_int", text: "9007199254740993" });
    expect(out.result.rows[2]?.[1]).toEqual({ kind: "binary", text: "deadbeef", length: 100, truncated: true });
  });

  it("sends a sort as an index and leaves it unset without one; a jump carries the key and its values", async () => {
    const seen: BrowseTableRequest[] = [];
    const transport = createRouterTransport(({ service }) => {
      service(DatabaseService, {
        browseTable: (req) => {
          seen.push(req);
          return create(BrowseTableResponseSchema, { queryId: "q", result: create(DbResultSchema, {}) });
        },
      });
    });
    const actions = createDatabaseQueryActions(createClient(DatabaseService, transport));
    const base = { sessionId: "s", workspaceId: "w", schema: "public", table: "t", filter: "x = 1", sortDesc: false, pageRows: 500 };
    await actions.browse({ ...base, sortColumn: null });
    await actions.browse({ ...base, sortColumn: 0, sortDesc: true });
    await actions.browse({
      ...base,
      filter: "",
      sortColumn: null,
      fkJump: {
        sourceSchema: "public",
        sourceTable: "orders",
        foreignKey: "orders_fk",
        values: [
          { kind: "int", text: "42", length: 2, truncated: false },
          { kind: "text", text: "a'b", length: 3, truncated: false },
          { kind: "bool", text: "true", length: 0, truncated: false },
        ],
      },
    });
    expect(seen[0]?.sortColumnIndex).toBeUndefined();
    expect(seen[0]?.filter).toBe("x = 1");
    expect(seen[1]).toMatchObject({ sortColumnIndex: 0, sortDesc: true });
    const jump = seen[2]?.fkJump;
    expect(jump).toMatchObject({ sourceSchema: "public", sourceTable: "orders", foreignKey: "orders_fk" });
    expect(jump?.values.map((x) => [x.kind, x.intValue, x.text, x.boolValue])).toEqual([
      [DbValueKind.INT, 42n, "", false],
      [DbValueKind.TEXT, 0n, "a'b", false],
      [DbValueKind.BOOL, 0n, "", true],
    ]);
  });

  it("classifies a refused filter and a lost session by the host's public code", async () => {
    const refuse = (publicCode: string) =>
      new ConnectError("refused", Code.InvalidArgument, undefined, [{ desc: ErrorDetailSchema, value: { code: publicCode } }]);
    let code = "database.invalid_filter";
    const transport = createRouterTransport(({ service }) => {
      service(DatabaseService, {
        browseTable: () => {
          throw refuse(code);
        },
      });
    });
    const actions = createDatabaseQueryActions(createClient(DatabaseService, transport));
    const req = { sessionId: "s", workspaceId: "w", schema: "p", table: "t", filter: "1; 2", sortColumn: null, sortDesc: false, pageRows: 1 };
    await expect(actions.browse(req)).rejects.toMatchObject({ kind: "invalid_filter" });
    code = "database.session_not_found";
    await expect(actions.browse(req)).rejects.toMatchObject({ kind: "session_gone" });
    code = "database.cursor_expired";
    await expect(actions.browse(req)).rejects.toBeInstanceOf(DbFailure);
  });

  it("reads pages, cells and counts; a refused count is a value, not a failure", async () => {
    const transport = createRouterTransport(({ service }) => {
      service(DatabaseService, {
        fetchPage: (req) =>
          create(FetchPageResponseSchema, { result: create(DbResultSchema, { rows: [{ cells: [v(DbValueKind.TEXT, { text: req.queryId })] }] }) }),
        fetchCell: (req) =>
          req.column === 0
            ? create(FetchCellResponseSchema, { kind: DbValueKind.TEXT, data: new TextEncoder().encode("héllo"), length: 6n })
            : create(FetchCellResponseSchema, { kind: DbValueKind.BINARY, data: new Uint8Array([0, 255, 16]), length: 3n, truncated: true }),
        countRows: (req) =>
          req.filter === "bad"
            ? create(CountRowsResponseSchema, { error: { errorCode: "database.query_failed", sqlState: "42703", message: "no such column", position: 1 } })
            : create(CountRowsResponseSchema, { rows: 12345n }),
        cancelQuery: () => create(CancelQueryResponseSchema, { canceled: true }),
      });
    });
    const actions = createDatabaseQueryActions(createClient(DatabaseService, transport));
    const s = { sessionId: "s", workspaceId: "w" };
    expect((await actions.fetchPage({ ...s, queryId: "q9", pageRows: 1000 })).rows[0]?.[0]?.text).toBe("q9");
    expect(await actions.fetchCell({ ...s, queryId: "q", row: 3, column: 0 })).toEqual({ kind: "text", text: "héllo", length: 6, truncated: false });
    expect(await actions.fetchCell({ ...s, queryId: "q", row: 3, column: 1 })).toEqual({ kind: "binary", text: "00ff10", length: 3, truncated: true });
    expect(await actions.count({ ...s, schema: "p", table: "t", filter: "" })).toEqual({ rows: 12345, error: null });
    expect(await actions.count({ ...s, schema: "p", table: "t", filter: "bad" })).toEqual({
      rows: 0,
      error: { code: "database.query_failed", sqlState: "42703", message: "no such column", position: 1 },
    });
    expect(await actions.cancel(s)).toBe(true);
  });
});
