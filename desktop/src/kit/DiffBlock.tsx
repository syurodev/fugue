import { FileDiff } from "lucide-react";
import { Badge } from "./Badge";
import { cn } from "./cn";
import { ScrollArea } from "./ScrollArea";

export type DiffLineType = "context" | "add" | "remove" | "hunk";

export interface DiffLine {
  type: DiffLineType;
  content: string;
  oldLine?: number;
  newLine?: number;
}

export interface DiffBlockProps {
  filePath: string;
  lines: readonly DiffLine[];
  className?: string;
}

const LINE_CLASSES: Record<DiffLineType, string> = {
  add: "bg-tone-success-bg text-tone-success-fg",
  remove: "bg-tone-danger-bg text-tone-danger-fg",
  hunk: "bg-surface-tinted text-fg-muted",
  context: "text-fg",
};

const LINE_PREFIX: Record<DiffLineType, string> = {
  add: "+",
  remove: "-",
  hunk: "@",
  context: " ",
};

/**
 * Compact unified diff viewer with file path header, +N / -M counters, and status soft-wash line styling.
 */
export function DiffBlock({ filePath, lines, className }: DiffBlockProps) {
  let added = 0;
  let removed = 0;
  const rows: Array<DiffLine & { id: string }> = [];
  let rowNum = 0;
  for (const line of lines) {
    rowNum += 1;
    if (line.type === "add") added += 1;
    else if (line.type === "remove") removed += 1;
    rows.push({ ...line, id: `D${rowNum}` });
  }

  return (
    <div className={cn("min-w-0 max-w-full overflow-hidden rounded-lg border border-border-subtle bg-canvas-bg", className)}>
      <div className="flex items-center justify-between gap-md border-b border-border-subtle bg-surface-base px-lg py-xs">
        <div className="flex min-w-0 items-center gap-sm">
          <FileDiff className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
          <span className="truncate font-mono text-code-small font-medium text-fg">{filePath}</span>
        </div>

        <div className="flex shrink-0 items-center gap-xs">
          <Badge variant="status" status="success" code>
            +{added}
          </Badge>
          <Badge variant="status" status="danger" code>
            -{removed}
          </Badge>
        </div>
      </div>

      <ScrollArea orientation="horizontal" viewportClassName="py-xs">
        <div className="min-w-full font-mono text-code-small">
          {rows.map((line) => (
            <div key={line.id} className={cn("flex items-baseline px-lg py-xxs", LINE_CLASSES[line.type])}>
              <span className="kit-tabular mr-sm w-[3ch] shrink-0 text-right text-fg-subtle select-none">{line.oldLine ?? ""}</span>
              <span className="kit-tabular mr-md w-[3ch] shrink-0 text-right text-fg-subtle select-none">{line.newLine ?? ""}</span>
              <span className="mr-sm w-[1ch] shrink-0 select-none">{line.type === "hunk" ? "" : LINE_PREFIX[line.type]}</span>
              <span className="whitespace-pre">{line.content || " "}</span>
            </div>
          ))}
        </div>
      </ScrollArea>
    </div>
  );
}
