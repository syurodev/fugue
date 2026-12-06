import { Table2 } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";
import {
  Badge,
  Banner,
  Button,
  CodeBlock,
  cn,
  LONG_BLOCK_LINES,
  MORPH_ICONS,
  MorphingIcon,
  ScrollArea,
  ShadcnTabs,
  ShadcnTabsContent,
  ShadcnTabsList,
  ShadcnTabsTrigger,
} from "../../../../../kit";
import { parseTabularPayload, serializeTabularCsv, serializeTabularJson, type TabularPayload } from "./parsers";
import type { ToolResultContext, ToolResultRenderer } from "./types";

const MAX_TABLE_ROWS = 100;

function CopyActionButton({ label, copiedLabel, getValue }: { readonly label: string; readonly copiedLabel: string; readonly getValue: () => string }) {
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 2000);
    return () => clearTimeout(timer);
  }, [copied]);

  const handleCopy = () => {
    const value = getValue();
    navigator.clipboard
      ?.writeText(value)
      .then(() => setCopied(true))
      .catch(() => {});
  };

  return (
    <Button
      type="button"
      size="xs"
      variant="ghost"
      onClick={handleCopy}
      icon={<MorphingIcon icon={copied ? MORPH_ICONS.check : MORPH_ICONS.copy} className={cn("size-3.5", copied && "text-status-success")} />}
    >
      {copied ? copiedLabel : label}
    </Button>
  );
}

function renderCellValue(value: unknown): ReactNode {
  if (value === null || value === undefined) {
    return <span className="inline-block rounded-xs bg-fill-soft px-xs py-xxs font-mono text-code-small italic text-fg-subtle">NULL</span>;
  }
  if (typeof value === "boolean") {
    return <span className="font-mono text-code-small text-syntax-keyword">{value ? "true" : "false"}</span>;
  }
  if (typeof value === "number") {
    return <span className="kit-tabular font-mono text-code-small text-syntax-number">{Number.isFinite(value) ? String(value) : "NaN"}</span>;
  }
  if (typeof value === "string") {
    return <span className="font-mono text-code-small text-fg">{value}</span>;
  }
  return <span className="font-mono text-code-small text-fg-muted">{JSON.stringify(value)}</span>;
}

function formatCellTitle(value: unknown): string | undefined {
  if (value === null || value === undefined) return "NULL";
  if (typeof value === "string") return value;
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  return JSON.stringify(value);
}

export interface DataTableViewProps {
  readonly data: TabularPayload;
  readonly rawText: string;
  readonly title?: string;
}

/** Compact scrollable data table with typed cells, CSV/JSON copy, truncation banner, and Table | Raw toggle. */
export function DataTableView({ data, rawText, title }: DataTableViewProps) {
  const [mode, setMode] = useState<"table" | "raw">("table");
  const rowLabel = data.truncated ? `${data.rows.length} of ${data.totalRows} rows` : `${data.totalRows} ${data.totalRows === 1 ? "row" : "rows"}`;

  return (
    <div className="flex min-w-0 flex-col gap-sm rounded-lg border border-border-subtle bg-surface-base p-md">
      <ShadcnTabs value={mode} onValueChange={(next) => setMode(next === "raw" ? "raw" : "table")} className="gap-0">
        <div className="flex flex-wrap items-center justify-between gap-sm">
          <div className="flex min-w-0 items-center gap-sm">
            <Table2 className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
            {title ? <span className="truncate text-label text-fg">{title}</span> : null}
            <Badge variant="neutral" code>
              {rowLabel}
            </Badge>
          </div>

          <div className="flex flex-wrap items-center gap-xs">
            <CopyActionButton label="Copy CSV" copiedLabel="Copied CSV" getValue={() => serializeTabularCsv(data)} />
            <CopyActionButton label="Copy JSON" copiedLabel="Copied JSON" getValue={() => serializeTabularJson(data)} />
            <ShadcnTabsList className="h-7">
              <ShadcnTabsTrigger value="table" className="px-2 text-xs">
                Table
              </ShadcnTabsTrigger>
              <ShadcnTabsTrigger value="raw" className="px-2 text-xs">
                Raw
              </ShadcnTabsTrigger>
            </ShadcnTabsList>
          </div>
        </div>

        <ShadcnTabsContent value="table" className="pt-sm">
          <div className="flex flex-col gap-sm">
            {data.truncated ? <Banner kind="warning" message={`Showing first ${data.rows.length} of ${data.totalRows} rows.`} /> : null}

            <ScrollArea orientation="both" className="max-h-80 rounded-md border border-border-subtle bg-canvas-bg">
              <table className="w-full border-collapse text-left">
                <thead className="sticky top-0 z-sticky border-b border-border-subtle bg-surface-raised">
                  <tr>
                    {data.columns.map((col) => (
                      <th key={col} scope="col" className="whitespace-nowrap px-md py-xs font-mono text-code-small font-medium text-fg-muted">
                        {col}
                      </th>
                    ))}
                  </tr>
                </thead>
                <tbody className="divide-y divide-border-subtle">
                  {data.rows.length === 0 ? (
                    <tr>
                      <td colSpan={data.columns.length} className="px-md py-md text-center text-small text-fg-subtle">
                        No rows returned.
                      </td>
                    </tr>
                  ) : (
                    data.rows.map((row, rowIndex) => (
                      // biome-ignore lint/suspicious/noArrayIndexKey: tabular rows have no guaranteed unique ID column
                      <tr key={rowIndex} className="transition-colors hover:bg-hover-wash">
                        {data.columns.map((col, colIndex) => {
                          const cell = row[colIndex];
                          return (
                            <td key={col} title={formatCellTitle(cell)} className="max-w-xs truncate whitespace-nowrap px-md py-xs align-top">
                              {renderCellValue(cell)}
                            </td>
                          );
                        })}
                      </tr>
                    ))
                  )}
                </tbody>
              </table>
            </ScrollArea>
          </div>
        </ShadcnTabsContent>

        <ShadcnTabsContent value="raw" className="pt-sm">
          <CodeBlock filename={title ?? "output"} language="json" code={rawText} showLineNumbers={false} maxLines={LONG_BLOCK_LINES} />
        </ShadcnTabsContent>
      </ShadcnTabs>
    </div>
  );
}

/** Structured renderer for tabular MCP/tool payloads. */
export const dataTableRenderer: ToolResultRenderer = {
  id: "core.data-table",
  priority: "structured",
  order: 20,
  match(ctx: ToolResultContext): boolean {
    return parseTabularPayload(ctx.text, MAX_TABLE_ROWS) !== null;
  },
  render(ctx: ToolResultContext): ReactNode {
    const data = parseTabularPayload(ctx.text, MAX_TABLE_ROWS);
    if (!data) return null;
    const title = ctx.mcp ? `${ctx.mcp.server}.${ctx.mcp.tool}` : ctx.toolName || "Table";
    return <DataTableView data={data} rawText={ctx.text} title={title} />;
  },
};
