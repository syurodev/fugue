import { dataTableRenderer } from "./DataTableRenderer";
import { jiraTaskCardRenderer } from "./JiraTaskCardRenderer";
import { jsonTreeRenderer } from "./JsonTreeRenderer";
import { mcpErrorRenderer } from "./McpErrorRenderer";
import { createToolResultRegistry } from "./registry";
import type { ToolResultRegistry } from "./types";

export { DataTableView, type DataTableViewProps, dataTableRenderer } from "./DataTableRenderer";
export { JiraTaskCardView, type JiraTaskCardViewProps, jiraTaskCardRenderer, readTimeLabel } from "./JiraTaskCardRenderer";
export { JsonTreeView, type JsonTreeViewProps, jsonTreeRenderer } from "./JsonTreeRenderer";
export { isJiraReadTool, JIRA_READ_TOOL_PATTERNS, type JiraIssueCard, jiraCardOf, parseJiraIssue } from "./jiraIssue";
export { McpErrorView, type McpErrorViewProps, mcpErrorRenderer } from "./McpErrorRenderer";
export {
  type McpErrorPayload,
  parseJsonPayload,
  parseMcpErrorPayload,
  parseTabularPayload,
  serializeTabularCsv,
  serializeTabularJson,
  type TabularPayload,
} from "./parsers";
export { createToolResultRegistry } from "./registry";
export {
  type McpToolRef,
  parseMcpToolName,
  type ToolResultContext,
  type ToolResultPriority,
  type ToolResultRegistry,
  type ToolResultRenderer,
} from "./types";

/**
 * Default tool-result renderer registry used by `ToolDetails`.
 *
 * The Jira task card (`priority: "module"`, task-hub §8.2 C2) outranks them all and only claims a finished Jira issue read.
 *
 * Built-in `priority: "structured"` renderers resolve in order:
 * 1. `mcpErrorRenderer` (order 10) — failed tool runs or MCP error envelopes
 * 2. `dataTableRenderer` (order 20) — tabular SQL/query datasets
 * 3. `jsonTreeRenderer` (order 30) — generic structured JSON payloads
 *
 * ## Registering Domain Module Renderers
 * Future domain modules (Database, API/HTTP, Git/PR, etc.) can override built-in
 * structured views by registering a `priority: "module"` renderer on
 * `defaultToolResultRegistry` (or a scoped `createToolResultRegistry()` instance):
 *
 * ```ts
 * import { defaultToolResultRegistry } from "../transcript/renderers";
 *
 * defaultToolResultRegistry.register({
 *   id: "database.postgres-explain",
 *   priority: "module",
 *   match: (ctx) => ctx.mcp?.server === "postgres" && ctx.mcp.tool === "explain",
 *   render: (ctx) => <PostgresExplainPlan text={ctx.text} />,
 * });
 * ```
 *
 * Because `"module"` outranks `"structured" > "text" > "raw"`, domain-specific
 * renderers always take precedence over generic `DataTableRenderer` and `JsonTreeRenderer`
 * while falling back cleanly when `match(ctx)` returns `false`.
 */
export const defaultToolResultRegistry: ToolResultRegistry = createToolResultRegistry();

defaultToolResultRegistry.register(jiraTaskCardRenderer);
defaultToolResultRegistry.register(mcpErrorRenderer);
defaultToolResultRegistry.register(dataTableRenderer);
defaultToolResultRegistry.register(jsonTreeRenderer);
