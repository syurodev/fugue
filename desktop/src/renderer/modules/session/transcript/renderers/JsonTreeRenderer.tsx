import { Braces, ChevronDown, ChevronRight } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";
import {
  Badge,
  Button,
  CodeBlock,
  cn,
  IconButton,
  LONG_BLOCK_LINES,
  MORPH_ICONS,
  MorphingIcon,
  ScrollArea,
  ShadcnTabs,
  ShadcnTabsContent,
  ShadcnTabsList,
  ShadcnTabsTrigger,
} from "../../../../../kit";
import { parseJsonPayload } from "./parsers";
import type { ToolResultContext, ToolResultRenderer } from "./types";

const DEFAULT_EXPANDED_DEPTH = 2;

function isPlainObject(value: unknown): value is Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return false;
  const proto = Object.getPrototypeOf(value);
  return proto === Object.prototype || proto === null;
}

function CopyButton({
  value,
  label = "Copy",
  copiedLabel = "Copied",
  compact = false,
}: {
  readonly value: string;
  readonly label?: string;
  readonly copiedLabel?: string;
  readonly compact?: boolean;
}) {
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), 2000);
    return () => clearTimeout(timer);
  }, [copied]);

  const handleCopy = () => {
    navigator.clipboard
      ?.writeText(value)
      .then(() => setCopied(true))
      .catch(() => {});
  };

  if (compact) {
    return (
      <IconButton
        size="xs"
        variant="ghost"
        label={copied ? copiedLabel : label}
        onClick={handleCopy}
        className="opacity-0 transition-opacity group-hover/json-row:opacity-100 focus-visible:opacity-100"
        icon={<MorphingIcon icon={copied ? MORPH_ICONS.check : MORPH_ICONS.copy} className={cn("size-3", copied && "text-status-success")} />}
      />
    );
  }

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

function renderPrimitive(value: unknown): ReactNode {
  if (value === null) {
    return <span className="font-mono text-code-small italic text-syntax-meta">null</span>;
  }
  if (typeof value === "boolean") {
    return <span className="font-mono text-code-small text-syntax-keyword">{value ? "true" : "false"}</span>;
  }
  if (typeof value === "number") {
    return <span className="kit-tabular font-mono text-code-small text-syntax-number">{Number.isFinite(value) ? String(value) : "NaN"}</span>;
  }
  if (typeof value === "string") {
    return <span className="break-all font-mono text-code-small text-syntax-string">{JSON.stringify(value)}</span>;
  }
  return <span className="font-mono text-code-small text-fg">{String(value)}</span>;
}

function serializeValue(value: unknown): string {
  if (typeof value === "string") return value;
  return JSON.stringify(value, null, 2) ?? String(value);
}

interface JsonNodeProps {
  readonly label?: string;
  readonly value: unknown;
  readonly depth: number;
}

function JsonNode({ label, value, depth }: JsonNodeProps) {
  const isArray = Array.isArray(value);
  const isObj = isPlainObject(value);
  const isContainer = isArray || isObj;
  const [expanded, setExpanded] = useState(depth <= DEFAULT_EXPANDED_DEPTH);

  if (!isContainer) {
    return (
      <div className="group/json-row flex items-start justify-between gap-sm rounded-xs px-xs py-xxs hover:bg-hover-wash">
        <div className="flex min-w-0 flex-wrap items-baseline gap-xs">
          {label !== undefined ? (
            <>
              <span className="font-mono text-code-small text-syntax-function">{label}</span>
              <span className="font-mono text-code-small text-syntax-operator">:</span>
            </>
          ) : null}
          {renderPrimitive(value)}
        </div>
        <CopyButton value={serializeValue(value)} label="Copy value" copiedLabel="Copied value" compact />
      </div>
    );
  }

  const entries: readonly (readonly [string, unknown])[] = isArray ? value.map((v, i) => [String(i), v] as const) : Object.entries(value);
  const openBracket = isArray ? "[" : "{";
  const closeBracket = isArray ? "]" : "}";
  const summary = isArray ? `${entries.length} ${entries.length === 1 ? "item" : "items"}` : `${entries.length} ${entries.length === 1 ? "key" : "keys"}`;

  if (entries.length === 0) {
    return (
      <div className="group/json-row flex items-center justify-between gap-sm rounded-xs px-xs py-xxs hover:bg-hover-wash">
        <div className="flex items-baseline gap-xs">
          {label !== undefined ? (
            <>
              <span className="font-mono text-code-small text-syntax-function">{label}</span>
              <span className="font-mono text-code-small text-syntax-operator">:</span>
            </>
          ) : null}
          <span className="font-mono text-code-small text-syntax-operator">
            {openBracket}
            {closeBracket}
          </span>
        </div>
        <CopyButton value={serializeValue(value)} label="Copy value" copiedLabel="Copied value" compact />
      </div>
    );
  }

  return (
    <div className="flex flex-col">
      <div className="group/json-row flex items-center justify-between gap-sm rounded-xs px-xs py-xxs hover:bg-hover-wash">
        <button
          type="button"
          aria-expanded={expanded}
          onClick={() => setExpanded((prev) => !prev)}
          className="kit-focus-ring flex min-w-0 flex-1 cursor-pointer items-center gap-xs rounded-xs text-left"
        >
          {expanded ? (
            <ChevronDown className="size-3.5 shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
          ) : (
            <ChevronRight className="size-3.5 shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
          )}
          {label !== undefined ? (
            <>
              <span className="font-mono text-code-small text-syntax-function">{label}</span>
              <span className="font-mono text-code-small text-syntax-operator">:</span>
            </>
          ) : null}
          <span className="font-mono text-code-small text-syntax-operator">{openBracket}</span>
          {!expanded ? (
            <span className="font-mono text-code-small text-fg-subtle">
              {summary} {closeBracket}
            </span>
          ) : null}
        </button>
        <CopyButton value={serializeValue(value)} label="Copy value" copiedLabel="Copied value" compact />
      </div>

      {expanded ? (
        <div className="ml-md flex flex-col border-l border-border-subtle pl-md">
          {entries.map(([key, child]) => (
            <JsonNode key={key} label={key} value={child} depth={depth + 1} />
          ))}
          <span className="px-xs font-mono text-code-small text-syntax-operator">{closeBracket}</span>
        </div>
      ) : null}
    </div>
  );
}

export interface JsonTreeViewProps {
  readonly value: unknown;
  readonly rawText: string;
  readonly title?: string;
}

/** Collapsible JSON tree viewer with syntax-colored primitives, copy button, and Structured | Raw toggle. */
export function JsonTreeView({ value, rawText, title }: JsonTreeViewProps) {
  const [mode, setMode] = useState<"structured" | "raw">("structured");
  const formattedJson = JSON.stringify(value, null, 2) ?? rawText;
  const typeLabel = Array.isArray(value) ? `Array(${value.length})` : isPlainObject(value) ? `Object(${Object.keys(value).length})` : typeof value;

  return (
    <div className="flex min-w-0 flex-col gap-sm rounded-lg border border-border-subtle bg-surface-base p-md">
      <ShadcnTabs value={mode} onValueChange={(next) => setMode(next === "raw" ? "raw" : "structured")} className="gap-0">
        <div className="flex flex-wrap items-center justify-between gap-sm">
          <div className="flex min-w-0 items-center gap-sm">
            <Braces className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
            {title ? <span className="truncate text-label text-fg">{title}</span> : null}
            <Badge variant="neutral" code>
              {typeLabel}
            </Badge>
          </div>

          <div className="flex flex-wrap items-center gap-xs">
            <CopyButton value={formattedJson} label="Copy JSON" copiedLabel="Copied JSON" />
            <ShadcnTabsList className="h-7">
              <ShadcnTabsTrigger value="structured" className="px-2 text-xs">
                Structured
              </ShadcnTabsTrigger>
              <ShadcnTabsTrigger value="raw" className="px-2 text-xs">
                Raw
              </ShadcnTabsTrigger>
            </ShadcnTabsList>
          </div>
        </div>

        <ShadcnTabsContent value="structured" className="pt-sm">
          <ScrollArea orientation="both" className="max-h-80 rounded-md border border-border-subtle bg-canvas-bg p-md">
            <JsonNode value={value} depth={0} />
          </ScrollArea>
        </ShadcnTabsContent>

        <ShadcnTabsContent value="raw" className="pt-sm">
          <CodeBlock filename={title ?? "output"} language="json" code={rawText} showLineNumbers={false} maxLines={LONG_BLOCK_LINES} />
        </ShadcnTabsContent>
      </ShadcnTabs>
    </div>
  );
}

/** Structured renderer for valid JSON payloads. */
export const jsonTreeRenderer: ToolResultRenderer = {
  id: "core.json-tree",
  priority: "structured",
  order: 30,
  match(ctx: ToolResultContext): boolean {
    const parsed = parseJsonPayload(ctx.text);
    return parsed.ok;
  },
  render(ctx: ToolResultContext): ReactNode {
    const parsed = parseJsonPayload(ctx.text);
    if (!parsed.ok) return null;
    const title = ctx.mcp ? `${ctx.mcp.server}.${ctx.mcp.tool}` : ctx.toolName || "JSON";
    return <JsonTreeView value={parsed.value} rawText={ctx.text} title={title} />;
  },
};
