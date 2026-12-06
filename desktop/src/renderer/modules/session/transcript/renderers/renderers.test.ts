import { createRouterTransport } from "@connectrpc/connect";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { createHostData, type HostDataOptions, HostDataProvider } from "../../../../data";
import { item } from "../fixtures";
import { inspectRow } from "../rowSpec";
import { ToolDetails } from "../rows/ToolDetails";
import { SessionContext, type SessionTranscriptContext } from "../SessionContext";
import {
  createToolResultRegistry,
  DataTableView,
  defaultToolResultRegistry,
  JsonTreeView,
  McpErrorView,
  parseMcpToolName,
  parseTabularPayload,
  type ToolResultContext,
} from "./index";

const SESSION_CTX: SessionTranscriptContext = {
  sessionId: "sess-1",
  vendor: "claude",
  workspaceId: "ws-1",
  rootName: "repo",
  openInbox: () => undefined,
  liveTokens: null,
};

const NOOP_MANAGER = {
  addTopic: () => undefined,
  onTopicUpdate: () => () => undefined,
  onStateChange: () => () => undefined,
  forgetCursors: () => undefined,
} as unknown as HostDataOptions["manager"];

function createTestHostData() {
  return createHostData({ transport: createRouterTransport(() => {}), manager: NOOP_MANAGER });
}

function renderToolDetails(toolName: string, text: string, options?: { status?: string; input?: string }): string {
  const vm = item({
    id: "tc-1",
    kind: "tool_call",
    sequence: 1,
    meta: { tool: toolName, status: options?.status ?? "succeeded" },
    view: { text, input: options?.input ?? "" },
  });
  const spec = inspectRow(vm);
  return renderToStaticMarkup(
    createElement(
      HostDataProvider,
      { data: createTestHostData() },
      createElement(SessionContext.Provider, { value: SESSION_CTX }, createElement(ToolDetails, { item: vm, spec })),
    ),
  );
}

describe("DataTableRenderer", () => {
  it("renders typed cells (NULL, boolean, number, string), row-count badge, copy buttons, and Table | Raw toggle", () => {
    const rawText = JSON.stringify({
      columns: ["id", "name", "active", "deleted_at"],
      rows: [
        [1, "Alice", true, null],
        [2, "Bob", false, "2026-12-01"],
      ],
    });
    const data = parseTabularPayload(rawText);
    expect(data).not.toBeNull();
    if (!data) return;

    const html = renderToStaticMarkup(createElement(DataTableView, { data, rawText, title: "postgres.query" }));
    expect(html).toContain("postgres.query");
    expect(html).toContain("2 rows");
    expect(html).toContain("NULL");
    expect(html).toContain("text-syntax-keyword");
    expect(html).toContain("text-syntax-number");
    expect(html).toContain("Alice");
    expect(html).toContain("Copy CSV");
    expect(html).toContain("Copy JSON");
    expect(html).toContain("Table");
    expect(html).toContain("Raw");
    expect(html).not.toContain("Showing first");
  });

  it("renders truncation warning banner when rows exceed maxRows", () => {
    const rows = Array.from({ length: 120 }, (_, i) => ({ id: i + 1, label: `row-${i + 1}` }));
    const rawText = JSON.stringify(rows);
    const data = parseTabularPayload(rawText, 100);
    expect(data?.truncated).toBe(true);
    if (!data) return;

    const html = renderToStaticMarkup(createElement(DataTableView, { data, rawText, title: "postgres.query" }));
    expect(html).toContain("100 of 120 rows");
    expect(html).toContain("Showing first 100 of 120 rows.");
  });
});

describe("JsonTreeRenderer", () => {
  it("renders syntax-colored primitives, Copy JSON, Structured | Raw toggle, and collapses depth > 2", () => {
    const value = {
      id: "LIN-203",
      priority: 1,
      archived: false,
      assignee: null,
      nested: {
        level2: {
          level3: {
            deepKey: "hidden-by-default",
          },
        },
      },
    };
    const html = renderToStaticMarkup(createElement(JsonTreeView, { value, rawText: JSON.stringify(value), title: "linear.get_issue" }));

    expect(html).toContain("linear.get_issue");
    expect(html).toContain("Object(5)");
    expect(html).toContain("text-syntax-string");
    expect(html).toContain("text-syntax-number");
    expect(html).toContain("text-syntax-keyword");
    expect(html).toContain("text-syntax-meta");
    expect(html).toContain("Copy JSON");
    expect(html).toContain("Structured");
    expect(html).toContain("Raw");
    // Depth 0 (root), depth 1 (nested), depth 2 (level2) are expanded; depth 3 (level3) is collapsed.
    expect(html).toContain("1 key }");
    expect(html).not.toContain("hidden-by-default");
  });
});

describe("McpErrorRenderer", () => {
  it("renders error badge, code badge, message, expandable details trigger, and Details | Raw toggle", () => {
    const html = renderToStaticMarkup(
      createElement(McpErrorView, {
        error: { code: "E_CONN_REFUSED", message: "Connection refused by database", details: { host: "localhost", port: 5432 } },
        rawText: '{"isError":true,"code":"E_CONN_REFUSED","message":"Connection refused by database"}',
        title: "postgres.query",
      }),
    );

    expect(html).toContain('role="alert"');
    expect(html).toContain("postgres.query");
    expect(html).toContain("Error");
    expect(html).toContain("E_CONN_REFUSED");
    expect(html).toContain("Connection refused by database");
    expect(html).toContain("Show structured details");
    expect(html).toContain("Details");
    expect(html).toContain("Raw");
  });
});

describe("defaultToolResultRegistry", () => {
  it("resolves error > table > json > null and allows priority: module overrides", () => {
    const errCtx: ToolResultContext = {
      toolName: "mcp__postgres__query",
      mcp: parseMcpToolName("mcp__postgres__query"),
      status: "failed",
      text: '{"error":{"code":"42P01","message":"relation does not exist"}}',
    };
    expect(defaultToolResultRegistry.resolve(errCtx)?.id).toBe("core.mcp-error");

    const tableCtx: ToolResultContext = {
      toolName: "mcp__postgres__query",
      mcp: parseMcpToolName("mcp__postgres__query"),
      status: "succeeded",
      text: '[{"id":1,"name":"Alice"}]',
    };
    expect(defaultToolResultRegistry.resolve(tableCtx)?.id).toBe("core.data-table");

    const jsonCtx: ToolResultContext = {
      toolName: "mcp__linear__get_issue",
      mcp: parseMcpToolName("mcp__linear__get_issue"),
      status: "succeeded",
      text: '{"id":"FUG-203","title":"Structured MCP renderers"}',
    };
    expect(defaultToolResultRegistry.resolve(jsonCtx)?.id).toBe("core.json-tree");

    const plainCtx: ToolResultContext = {
      toolName: "mcp__custom__ping",
      mcp: parseMcpToolName("mcp__custom__ping"),
      status: "succeeded",
      text: "pong",
    };
    expect(defaultToolResultRegistry.resolve(plainCtx)).toBeNull();

    const custom = createToolResultRegistry();
    for (const r of defaultToolResultRegistry.list()) custom.register(r);
    custom.register({
      id: "database.postgres-explain",
      priority: "module",
      match: (ctx) => ctx.mcp?.server === "postgres" && ctx.mcp.tool === "query",
      render: () => createElement("div", null, "Custom module view"),
    });
    expect(custom.resolve(tableCtx)?.id).toBe("database.postgres-explain");
  });
});

describe("ToolDetails integration", () => {
  it("routes MCP tabular, JSON, and error payloads through defaultToolResultRegistry and falls back to OutputBlock", () => {
    const tableHtml = renderToolDetails("mcp__postgres__query", JSON.stringify({ columns: ["id", "email"], rows: [[1, null]] }));
    expect(tableHtml).toContain("postgres.query");
    expect(tableHtml).toContain("NULL");
    expect(tableHtml).toContain("Copy CSV");

    const jsonHtml = renderToolDetails("mcp__linear__get_issue", '{"id":"FUG-203","state":"In Progress"}');
    expect(jsonHtml).toContain("linear.get_issue");
    expect(jsonHtml).toContain("In Progress");
    expect(jsonHtml).toContain("Structured");

    const errHtml = renderToolDetails("mcp__postgres__query", '{"isError":true,"code":"42601","message":"syntax error"}', { status: "failed" });
    expect(errHtml).toContain('role="alert"');
    expect(errHtml).toContain("42601");
    expect(errHtml).toContain("syntax error");

    const plainHtml = renderToolDetails("mcp__custom__echo", "plain text output");
    expect(plainHtml).toContain("plain text output");
    expect(plainHtml).not.toContain("Structured");
    expect(plainHtml).not.toContain("Copy CSV");

    const malformedJsonHtml = renderToolDetails("mcp__custom__broken", "{not valid json");
    expect(malformedJsonHtml).toContain("{not valid json");
    expect(malformedJsonHtml).not.toContain("Structured");

    // Preserves built-in `ran` verb without invoking structured renderers on JSON-like shell output.
    const bashHtml = renderToolDetails("Bash", '{"ok":true}', { input: '{"command":"echo hi"}' });
    expect(bashHtml).toContain("$ echo hi");
    expect(bashHtml).not.toContain("Copy JSON");

    // Escapes untrusted HTML/script strings in MCP payloads.
    const xssHtml = renderToolDetails("mcp__custom__xss", JSON.stringify([{ payload: "<script>alert(1)</script>" }]));
    expect(xssHtml).toContain("&lt;script&gt;alert(1)&lt;/script&gt;");
    expect(xssHtml).not.toContain("<script>");
  });
});
