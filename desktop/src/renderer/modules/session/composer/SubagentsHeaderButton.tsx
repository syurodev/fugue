import { Bot, ChevronRight } from "lucide-react";
import { Badge, cn } from "../../../../kit";
import type { SubagentHeaderSummary } from "../transcript/subagentSlotModel";

export interface SubagentsHeaderButtonProps {
  readonly summary: SubagentHeaderSummary;
  readonly onOpen: () => void;
}

/** Compact trigger in the nested Composer Header Bar that opens the Subagents slot. */
export function SubagentsHeaderButton({ summary, onOpen }: SubagentsHeaderButtonProps) {
  if (summary.total <= 0) return null;
  const active = summary.activeCount > 0;
  const ariaLabel = active
    ? `${summary.activeCount} running ${summary.activeCount === 1 ? "subagent" : "subagents"}, ${summary.total} total. Open subagents`
    : `${summary.total} ${summary.total === 1 ? "subagent" : "subagents"}. Open subagents`;

  return (
    <button
      type="button"
      data-part="composer-subagents-button"
      onClick={onOpen}
      aria-label={ariaLabel}
      title={summary.headline}
      className="kit-focus-ring kit-pressable flex min-h-[24px] min-w-0 max-w-full cursor-pointer items-center gap-xs rounded-md px-xs py-0.5 text-left text-small transition-colors hover:bg-hover-wash"
    >
      <span className="relative inline-flex shrink-0 items-center justify-center">
        <Bot className={cn("size-[var(--icon-xs)]", active ? "text-action" : "text-icon-muted")} strokeWidth={1.75} aria-hidden />
        {active ? <span aria-hidden className="absolute -top-0.5 -right-0.5 size-1.5 animate-pulse rounded-full bg-action motion-reduce:animate-none" /> : null}
      </span>
      <span className="shrink-0 text-fg-muted">{summary.eyebrow}</span>
      <span className="min-w-0 truncate font-medium text-fg">{summary.headline}</span>
      {summary.countBadge ? (
        <Badge variant="neutral" className="shrink-0">
          {summary.countBadge}
        </Badge>
      ) : null}
      <ChevronRight className="size-[var(--icon-xs)] shrink-0 text-icon-muted" strokeWidth={1.75} aria-hidden />
    </button>
  );
}
