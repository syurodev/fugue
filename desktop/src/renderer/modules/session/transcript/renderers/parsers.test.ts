import { describe, expect, it } from "vitest";
import { parseJsonPayload, parseMcpErrorPayload, parseTabularPayload, serializeTabularCsv, serializeTabularJson } from "./parsers";
import type { ToolResultContext } from "./types";

function makeCtx(overrides: Partial<ToolResultContext> = {}): ToolResultContext {
  return {
    toolName: "mcp__postgres__query",
    mcp: { server: "postgres", tool: "query" },
    status: "completed",
    text: "",
    ...overrides,
  };
}

describe("parseJsonPayload", () => {
  it("parses valid JSON values including whitespace-padded payloads", () => {
    expect(parseJsonPayload('  {"a": 1, "b": [true, null]} \n')).toEqual({
      ok: true,
      value: { a: 1, b: [true, null] },
    });
    expect(parseJsonPayload("[1, 2, 3]")).toEqual({ ok: true, value: [1, 2, 3] });
    expect(parseJsonPayload("false")).toEqual({ ok: true, value: false });
  });

  it("returns ok: false for empty or malformed inputs", () => {
    expect(parseJsonPayload("")).toEqual({ ok: false });
    expect(parseJsonPayload("   \n\t ")).toEqual({ ok: false });
    expect(parseJsonPayload("{invalid json")).toEqual({ ok: false });
    expect(parseJsonPayload("plain text")).toEqual({ ok: false });
  });
});

describe("parseTabularPayload", () => {
  it("parses explicit { columns, rows } with array rows", () => {
    const input = JSON.stringify({
      columns: ["id", "name", "active"],
      rows: [
        [1, "alice", true],
        [2, "bob", false],
      ],
    });

    expect(parseTabularPayload(input)).toEqual({
      columns: ["id", "name", "active"],
      rows: [
        [1, "alice", true],
        [2, "bob", false],
      ],
      totalRows: 2,
      truncated: false,
    });
  });

  it("parses explicit { columns, rows } with record rows and empty rows", () => {
    const withRecords = JSON.stringify({
      columns: ["name", "role"],
      rows: [
        { role: "admin", name: "alice" },
        { name: "bob", role: "viewer" },
      ],
    });
    expect(parseTabularPayload(withRecords)).toEqual({
      columns: ["name", "role"],
      rows: [
        ["alice", "admin"],
        ["bob", "viewer"],
      ],
      totalRows: 2,
      truncated: false,
    });

    const emptyRows = JSON.stringify({ columns: ["id", "name"], rows: [] });
    expect(parseTabularPayload(emptyRows)).toEqual({
      columns: ["id", "name"],
      rows: [],
      totalRows: 0,
      truncated: false,
    });
  });

  it("auto-detects non-empty arrays of uniform plain JSON objects", () => {
    const input = JSON.stringify([
      { id: 1, status: "open" },
      { status: "closed", id: 2 },
    ]);

    expect(parseTabularPayload(input)).toEqual({
      columns: ["id", "status"],
      rows: [
        [1, "open"],
        [2, "closed"],
      ],
      totalRows: 2,
      truncated: false,
    });
  });

  it("truncates rows to maxRows while preserving totalRows", () => {
    const input = JSON.stringify([{ id: 1 }, { id: 2 }, { id: 3 }, { id: 4 }]);

    expect(parseTabularPayload(input, 2)).toEqual({
      columns: ["id"],
      rows: [[1], [2]],
      totalRows: 4,
      truncated: true,
    });
  });

  it("rejects non-uniform arrays, empty arrays, empty columns, and malformed JSON", () => {
    expect(parseTabularPayload("[]")).toBeNull();
    expect(parseTabularPayload("[{}]")).toBeNull();
    expect(parseTabularPayload('[{"a": 1}, {"b": 2}]')).toBeNull();
    expect(parseTabularPayload('[{"a": 1}, {"a": 1, "b": 2}]')).toBeNull();
    expect(parseTabularPayload('[{"a": 1}, "not-an-object"]')).toBeNull();
    expect(parseTabularPayload('{"columns": [], "rows": []}')).toBeNull();
    expect(parseTabularPayload('{"columns": ["a"], "rows": ["bad"]}')).toBeNull();
    expect(parseTabularPayload("not json")).toBeNull();
  });
});

describe("parseMcpErrorPayload", () => {
  it("parses { isError: true } MCP error responses", () => {
    const ctx = makeCtx({
      text: JSON.stringify({
        isError: true,
        code: "ENOENT",
        message: "File not found",
        details: { path: "/tmp/missing.txt" },
      }),
    });

    expect(parseMcpErrorPayload(ctx)).toEqual({
      code: "ENOENT",
      message: "File not found",
      details: { path: "/tmp/missing.txt" },
    });
  });

  it("extracts text from MCP content array when isError is true", () => {
    const ctx = makeCtx({
      text: JSON.stringify({
        isError: true,
        content: [{ type: "text", text: "Permission denied" }],
      }),
    });

    expect(parseMcpErrorPayload(ctx)).toEqual({
      message: "Permission denied",
    });
  });

  it("parses { error: string } and { error: object } shapes", () => {
    expect(
      parseMcpErrorPayload(
        makeCtx({
          text: JSON.stringify({ error: "Connection refused", code: 503 }),
        }),
      ),
    ).toEqual({
      code: "503",
      message: "Connection refused",
    });

    expect(
      parseMcpErrorPayload(
        makeCtx({
          text: JSON.stringify({
            error: {
              code: "RATE_LIMIT",
              message: "Too many requests",
              data: { retryAfter: 30 },
            },
          }),
        }),
      ),
    ).toEqual({
      code: "RATE_LIMIT",
      message: "Too many requests",
      details: { retryAfter: 30 },
    });

    expect(
      parseMcpErrorPayload(
        makeCtx({
          text: JSON.stringify({
            isError: true,
            error: {
              code: "QUERY_TIMEOUT",
              message: "Statement timed out",
              details: { timeoutMs: 5000 },
            },
          }),
        }),
      ),
    ).toEqual({
      code: "QUERY_TIMEOUT",
      message: "Statement timed out",
      details: { timeoutMs: 5000 },
    });
  });

  it("detects failed status even with plain-text or empty output", () => {
    expect(parseMcpErrorPayload(makeCtx({ status: "failed", text: "boom" }))).toEqual({
      message: "boom",
    });
    expect(parseMcpErrorPayload(makeCtx({ status: "error", text: "" }))).toEqual({
      message: "Tool mcp__postgres__query error",
    });
  });

  it("returns null for successful non-error results", () => {
    expect(parseMcpErrorPayload(makeCtx({ status: "completed", text: '{"ok": true}' }))).toBeNull();
    expect(parseMcpErrorPayload(makeCtx({ status: "completed", text: '{"error": null}' }))).toBeNull();
    expect(parseMcpErrorPayload(makeCtx({ status: "completed", text: "plain success" }))).toBeNull();
  });
});

describe("tabular serialization", () => {
  const payload = {
    columns: ["name", "note", "count"],
    rows: [
      ["alice", 'hello, "world"', 3],
      ["bob", "line1\nline2", null],
      ["carol", false, 0],
    ],
    totalRows: 3,
    truncated: false,
  };

  it("serializes TabularPayload to RFC 4180 CSV", () => {
    expect(serializeTabularCsv(payload)).toBe('name,note,count\nalice,"hello, ""world""",3\nbob,"line1\nline2",\ncarol,false,0');
  });

  it("serializes TabularPayload to JSON records", () => {
    expect(JSON.parse(serializeTabularJson(payload))).toEqual([
      { name: "alice", note: 'hello, "world"', count: 3 },
      { name: "bob", note: "line1\nline2", count: null },
      { name: "carol", note: false, count: 0 },
    ]);
  });
});
