import { Collapsible as BaseCollapsible } from "@base-ui/react/collapsible";
import { ChevronRight, Terminal } from "lucide-react";
import type { ReactNode } from "react";
import { Badge } from "./Badge";
import { CodeBlock } from "./CodeBlock";
import { cn } from "./cn";
import type { StatusKind } from "./tokens";

export type ToolCallStatus = "running" | "success" | "error" | "denied";

export interface ToolCallCardProps {
  name: string;
  summary?: string;
  status: ToolCallStatus;
  durationLabel?: string;
  icon?: ReactNode;
  input?: string;
  output?: string;
  inputLanguage?: string;
  outputLanguage?: string;
  open?: boolean;
  defaultOpen?: boolean;
  onOpenChange?: (open: boolean) => void;
  className?: string;
}

const STATUS_BADGE: Record<ToolCallStatus, { status: StatusKind; label: string; busy?: boolean }> = {
  running: { status: "info", label: "running", busy: true },
  success: { status: "success", label: "done" },
  error: { status: "danger", label: "error" },
  denied: { status: "warning", label: "denied" },
};

/**
 * Collapsible tool invocation card backed by Base UI Collapsible with status badge and CodeBlock previews.
 */
export function ToolCallCard({
  name,
  summary,
  status,
  durationLabel,
  icon,
  input,
  output,
  inputLanguage = "json",
  outputLanguage = "text",
  open,
  defaultOpen = false,
  onOpenChange,
  className,
}: ToolCallCardProps) {
  const badge = STATUS_BADGE[status];
  const hasDetails = Boolean(input || output);

  return (
    <BaseCollapsible.Root
      open={open}
      defaultOpen={defaultOpen}
      onOpenChange={(next) => onOpenChange?.(next)}
      className={cn("overflow-hidden rounded-lg border border-border-subtle bg-surface-base", className)}
    >
      <BaseCollapsible.Trigger
        disabled={!hasDetails}
        className={cn(
          "kit-focus-ring group flex w-full items-center justify-between gap-md px-lg py-md text-left select-none transition-colors",
          hasDetails ? "cursor-pointer hover:bg-hover-wash" : "cursor-default",
        )}
      >
        <div className="flex min-w-0 flex-1 items-center gap-md">
          <span className="inline-flex shrink-0 items-center text-icon-muted">
            {icon ?? <Terminal className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
          </span>
          <span className="shrink-0 font-mono text-code-small font-medium text-fg">{name}</span>
          {summary ? <span className="min-w-0 truncate text-small text-fg-muted">{summary}</span> : null}
        </div>

        <div className="flex shrink-0 items-center gap-sm">
          {durationLabel ? <span className="kit-tabular font-mono text-code-small text-fg-subtle">{durationLabel}</span> : null}
          <Badge variant="status" status={badge.status} busy={badge.busy}>
            {badge.label}
          </Badge>
          {hasDetails ? (
            <ChevronRight
              className="size-[var(--icon-sm)] text-icon-muted transition-transform duration-[var(--duration-snappy)] group-data-[panel-open]:rotate-90"
              strokeWidth={1.5}
              aria-hidden
            />
          ) : null}
        </div>
      </BaseCollapsible.Trigger>

      {hasDetails ? (
        <BaseCollapsible.Panel className="flex flex-col gap-md border-t border-border-subtle bg-canvas-bg p-md">
          {input ? <CodeBlock filename="input" language={inputLanguage} code={input} showLineNumbers={false} /> : null}
          {output ? <CodeBlock filename="output" language={outputLanguage} code={output} showLineNumbers={false} /> : null}
        </BaseCollapsible.Panel>
      ) : null}
    </BaseCollapsible.Root>
  );
}
