import type { ReactNode } from "react";

/** Parsed reference to an MCP tool named `mcp__<server>__<tool>`. */
export interface McpToolRef {
  readonly server: string;
  readonly tool: string;
}

/**
 * Parses an MCP tool name of the form `mcp__<server>__<tool>`.
 * Returns `null` for non-MCP tools or malformed names.
 */
export function parseMcpToolName(name: string): McpToolRef | null {
  if (!name.startsWith("mcp__")) return null;
  const rest = name.slice(5);
  const sep = rest.indexOf("__");
  if (sep <= 0) return null;
  const server = rest.slice(0, sep);
  const tool = rest.slice(sep + 2);
  if (!tool) return null;
  return { server, tool };
}

/** Normalized context passed to tool result renderers and parsers. */
export interface ToolResultContext {
  readonly toolName: string;
  readonly mcp: McpToolRef | null;
  readonly status: string;
  readonly text: string;
  readonly input?: string;
  readonly mimeType?: string;
  /** When the tool result arrived (ms since epoch); a card shows it as the read time. */
  readonly atMs?: number;
}

/**
 * Deterministic renderer resolution tiers, ordered from highest to lowest precedence:
 * `module` > `structured` > `text` > `raw`.
 */
export type ToolResultPriority = "module" | "structured" | "text" | "raw";

/** A pluggable renderer that can match and render a tool result. */
export interface ToolResultRenderer {
  readonly id: string;
  readonly priority: ToolResultPriority;
  readonly order?: number;
  match(ctx: ToolResultContext): boolean;
  render(ctx: ToolResultContext): ReactNode;
}

/** Registry of tool result renderers with deterministic priority resolution. */
export interface ToolResultRegistry {
  register(r: ToolResultRenderer): void;
  resolve(ctx: ToolResultContext): ToolResultRenderer | null;
  list(): readonly ToolResultRenderer[];
}
