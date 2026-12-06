import { AlertCircle, ChevronDown, ChevronRight } from "lucide-react";
import { type ReactNode, useState } from "react";
import { Badge, Button, CodeBlock, LONG_BLOCK_LINES, ShadcnTabs, ShadcnTabsContent, ShadcnTabsList, ShadcnTabsTrigger } from "../../../../../kit";
import { type McpErrorPayload, parseJsonPayload, parseMcpErrorPayload } from "./parsers";
import type { ToolResultContext, ToolResultRenderer } from "./types";

export interface McpErrorViewProps {
  readonly error: McpErrorPayload;
  readonly rawText: string;
  readonly title?: string;
}

/** Typed MCP error card with code badge, clean message, expandable details, and Details | Raw toggle. */
export function McpErrorView({ error, rawText, title }: McpErrorViewProps) {
  const [mode, setMode] = useState<"details" | "raw">("details");
  const [detailsOpen, setDetailsOpen] = useState(false);
  const hasDetails = error.details !== undefined;
  const formattedDetails = hasDetails
    ? typeof error.details === "string"
      ? error.details
      : (JSON.stringify(error.details, null, 2) ?? String(error.details))
    : "";
  const rawIsJson = parseJsonPayload(rawText).ok;

  return (
    <div role="alert" className="flex min-w-0 flex-col gap-sm rounded-lg border border-status-danger/30 bg-surface-base p-md">
      <ShadcnTabs value={mode} onValueChange={(next) => setMode(next === "raw" ? "raw" : "details")} className="gap-0">
        <div className="flex flex-wrap items-center justify-between gap-sm">
          <div className="flex min-w-0 flex-wrap items-center gap-sm">
            <AlertCircle className="size-[var(--icon-sm)] shrink-0 text-status-danger" strokeWidth={1.5} aria-hidden />
            {title ? <span className="truncate text-label text-fg">{title}</span> : null}
            <Badge variant="status" status="danger">
              Error
            </Badge>
            {error.code ? (
              <Badge variant="status" status="danger" code>
                {error.code}
              </Badge>
            ) : null}
          </div>

          <ShadcnTabsList className="h-7">
            <ShadcnTabsTrigger value="details" className="px-2 text-xs">
              Details
            </ShadcnTabsTrigger>
            <ShadcnTabsTrigger value="raw" className="px-2 text-xs">
              Raw
            </ShadcnTabsTrigger>
          </ShadcnTabsList>
        </div>

        <ShadcnTabsContent value="details" className="pt-sm">
          <div className="flex flex-col gap-sm">
            <div className="rounded-md bg-tone-danger-bg px-md py-sm text-body text-tone-danger-fg">{error.message}</div>

            {hasDetails ? (
              <div className="flex flex-col gap-xs">
                <Button
                  type="button"
                  size="xs"
                  variant="ghost"
                  aria-expanded={detailsOpen}
                  onClick={() => setDetailsOpen((prev) => !prev)}
                  icon={
                    detailsOpen ? (
                      <ChevronDown className="size-3.5 text-icon-muted" strokeWidth={1.5} aria-hidden />
                    ) : (
                      <ChevronRight className="size-3.5 text-icon-muted" strokeWidth={1.5} aria-hidden />
                    )
                  }
                >
                  {detailsOpen ? "Hide structured details" : "Show structured details"}
                </Button>

                {detailsOpen ? (
                  <CodeBlock
                    filename="details"
                    language={typeof error.details === "string" ? "text" : "json"}
                    code={formattedDetails}
                    showLineNumbers={false}
                    maxLines={LONG_BLOCK_LINES}
                  />
                ) : null}
              </div>
            ) : null}
          </div>
        </ShadcnTabsContent>

        <ShadcnTabsContent value="raw" className="pt-sm">
          <CodeBlock
            filename={title ?? "error"}
            language={rawIsJson ? "json" : "text"}
            code={rawText || error.message}
            showLineNumbers={false}
            maxLines={LONG_BLOCK_LINES}
          />
        </ShadcnTabsContent>
      </ShadcnTabs>
    </div>
  );
}

/** Structured renderer for failed tool results and MCP error payloads. */
export const mcpErrorRenderer: ToolResultRenderer = {
  id: "core.mcp-error",
  priority: "structured",
  order: 10,
  match(ctx: ToolResultContext): boolean {
    return parseMcpErrorPayload(ctx) !== null;
  },
  render(ctx: ToolResultContext): ReactNode {
    const error = parseMcpErrorPayload(ctx);
    if (!error) return null;
    const title = ctx.mcp ? `${ctx.mcp.server}.${ctx.mcp.tool}` : ctx.toolName || undefined;
    return <McpErrorView error={error} rawText={ctx.text} title={title} />;
  },
};
