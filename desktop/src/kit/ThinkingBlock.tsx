import { Collapsible as BaseCollapsible } from "@base-ui/react/collapsible";
import { ChevronRight, Sparkles } from "lucide-react";
import type { ReactNode } from "react";
import { cn } from "./cn";
import { Spinner } from "./Spinner";

export interface ThinkingBlockProps {
  title?: string;
  content?: string;
  children?: ReactNode;
  streaming?: boolean;
  durationLabel?: string;
  open?: boolean;
  defaultOpen?: boolean;
  onOpenChange?: (open: boolean) => void;
  className?: string;
}

/**
 * Collapsible reasoning trace block backed by Base UI Collapsible.
 */
export function ThinkingBlock({
  title,
  content,
  children,
  streaming = false,
  durationLabel,
  open,
  defaultOpen = false,
  onOpenChange,
  className,
}: ThinkingBlockProps) {
  const heading = title ?? (streaming ? "Thinking..." : "Thought process");

  return (
    <BaseCollapsible.Root
      open={open}
      defaultOpen={defaultOpen}
      onOpenChange={(next) => onOpenChange?.(next)}
      className={cn("flex flex-col gap-xs rounded-lg border border-border-subtle bg-surface-base px-lg py-md", className)}
    >
      <BaseCollapsible.Trigger
        className={cn("kit-focus-ring group flex w-full cursor-pointer items-center justify-between gap-md rounded-xs text-left select-none")}
      >
        <span className="flex min-w-0 items-center gap-sm">
          {streaming ? (
            <Spinner size="xs" className="text-status-info" />
          ) : (
            <Sparkles className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
          )}
          <span className={cn("truncate text-label", streaming ? "text-fg" : "text-fg-muted")}>{heading}</span>
        </span>

        <span className="flex shrink-0 items-center gap-sm">
          {durationLabel ? <span className="kit-tabular font-mono text-code-small text-fg-subtle">{durationLabel}</span> : null}
          <ChevronRight
            className="size-[var(--icon-sm)] text-icon-muted transition-transform duration-[var(--duration-snappy)] group-data-[panel-open]:rotate-90"
            strokeWidth={1.5}
            aria-hidden
          />
        </span>
      </BaseCollapsible.Trigger>

      <BaseCollapsible.Panel className="overflow-hidden pt-xs">
        <div className="border-l-2 border-border-subtle pl-lg text-body text-fg-muted">{children ?? <p className="m-0 whitespace-pre-wrap">{content}</p>}</div>
      </BaseCollapsible.Panel>
    </BaseCollapsible.Root>
  );
}
