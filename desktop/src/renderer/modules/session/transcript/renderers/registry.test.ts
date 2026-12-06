import { describe, expect, it } from "vitest";
import { createToolResultRegistry } from "./registry";
import { parseMcpToolName, type ToolResultContext, type ToolResultPriority, type ToolResultRenderer } from "./types";

function makeCtx(overrides: Partial<ToolResultContext> = {}): ToolResultContext {
  return {
    toolName: "mcp__postgres__query",
    mcp: { server: "postgres", tool: "query" },
    status: "completed",
    text: "{}",
    ...overrides,
  };
}

function makeRenderer(id: string, priority: ToolResultPriority, match: (ctx: ToolResultContext) => boolean = () => true, order?: number): ToolResultRenderer {
  return {
    id,
    priority,
    ...(order !== undefined ? { order } : {}),
    match,
    render: (ctx) => `${id}:${ctx.toolName}`,
  };
}

describe("parseMcpToolName", () => {
  it("parses standard mcp__<server>__<tool> names", () => {
    expect(parseMcpToolName("mcp__postgres__query")).toEqual({
      server: "postgres",
      tool: "query",
    });
    expect(parseMcpToolName("mcp__github-enterprise__create_issue")).toEqual({
      server: "github-enterprise",
      tool: "create_issue",
    });
  });

  it("preserves double underscores inside the tool name", () => {
    expect(parseMcpToolName("mcp__custom__v2__run_query")).toEqual({
      server: "custom",
      tool: "v2__run_query",
    });
  });

  it("returns null for non-MCP or malformed tool names", () => {
    expect(parseMcpToolName("read_file")).toBeNull();
    expect(parseMcpToolName("mcp__")).toBeNull();
    expect(parseMcpToolName("mcp__postgres")).toBeNull();
    expect(parseMcpToolName("mcp__postgres__")).toBeNull();
    expect(parseMcpToolName("mcp____query")).toBeNull();
    expect(parseMcpToolName("")).toBeNull();
  });
});

describe("createToolResultRegistry", () => {
  it("resolves renderers in deterministic priority order: module > structured > text > raw", () => {
    const registry = createToolResultRegistry();
    registry.register(makeRenderer("raw", "raw"));
    registry.register(makeRenderer("text", "text"));
    registry.register(makeRenderer("structured", "structured"));
    registry.register(makeRenderer("module", "module"));

    expect(registry.list().map((r) => r.id)).toEqual(["module", "structured", "text", "raw"]);
    expect(registry.resolve(makeCtx())?.id).toBe("module");
  });

  it("uses numeric order as a tie-breaker within the same priority", () => {
    const registry = createToolResultRegistry();
    registry.register(makeRenderer("s-late", "structured", () => true, 20));
    registry.register(makeRenderer("s-default", "structured"));
    registry.register(makeRenderer("s-early", "structured", () => true, -5));

    expect(registry.list().map((r) => r.id)).toEqual(["s-early", "s-default", "s-late"]);
    expect(registry.resolve(makeCtx())?.id).toBe("s-early");
  });

  it("preserves registration order when priority and order are equal", () => {
    const registry = createToolResultRegistry();
    registry.register(makeRenderer("first", "structured", () => true, 1));
    registry.register(makeRenderer("second", "structured", () => true, 1));
    registry.register(makeRenderer("third", "structured", () => true, 1));

    expect(registry.list().map((r) => r.id)).toEqual(["first", "second", "third"]);
    expect(registry.resolve(makeCtx())?.id).toBe("first");
  });

  it("falls back to lower-priority matching renderers when higher ones do not match", () => {
    const registry = createToolResultRegistry();
    registry.register(makeRenderer("module-slack", "module", (ctx) => ctx.mcp?.server === "slack"));
    registry.register(makeRenderer("structured-table", "structured", (ctx) => ctx.text.includes("columns")));
    registry.register(makeRenderer("raw-fallback", "raw", () => true));

    expect(registry.resolve(makeCtx({ text: "plain text" }))?.id).toBe("raw-fallback");
    expect(registry.resolve(makeCtx({ text: '{"columns":["a"],"rows":[]}' }))?.id).toBe("structured-table");
    expect(registry.resolve(makeCtx({ mcp: { server: "slack", tool: "post" }, text: "ok" }))?.id).toBe("module-slack");
  });

  it("returns null when no renderer matches", () => {
    const registry = createToolResultRegistry();
    registry.register(makeRenderer("only-slack", "module", (ctx) => ctx.mcp?.server === "slack"));

    expect(registry.resolve(makeCtx())).toBeNull();
  });

  it("replaces an existing renderer when registered with the same id", () => {
    const registry = createToolResultRegistry();
    registry.register(makeRenderer("custom", "raw"));
    registry.register(makeRenderer("custom", "module"));

    expect(registry.list()).toHaveLength(1);
    expect(registry.list()[0]?.priority).toBe("module");
  });
});
