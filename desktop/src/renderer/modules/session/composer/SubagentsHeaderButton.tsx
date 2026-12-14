import { Bot } from "lucide-react";
import { Avatar, AvatarBadge, AvatarFallback, AvatarGroup, AvatarGroupCount, cn, Tooltip } from "../../../../kit";
import type { SubagentHeaderSummary, SubagentRun } from "../transcript/subagentSlotModel";
import { buildSubagentAvatars, failedCount, type SubagentAvatarSpec, type SubagentTint, subagentAriaLabel, subagentTooltip } from "./subagentAvatarModel";

export interface SubagentsHeaderButtonProps {
  readonly summary: SubagentHeaderSummary;
  /** The runs behind the summary, in the summary's order; the avatars follow it. */
  readonly runs: readonly SubagentRun[];
  readonly onOpen: () => void;
}

// Static class names so Tailwind sees them; every pair is an existing tone token.
const TINT: Record<SubagentTint, string> = {
  teal: "bg-tone-teal-bg text-tone-teal-fg",
  blue: "bg-tone-blue-bg text-tone-blue-fg",
  violet: "bg-tone-violet-bg text-tone-violet-fg",
  pink: "bg-tone-pink-bg text-tone-pink-fg",
};

function SubagentAvatar({ spec }: { readonly spec: SubagentAvatarSpec }) {
  return (
    // The tone tints are translucent; the opaque base keeps the overlapped neighbour from showing through.
    <Avatar size="sm" aria-hidden className="bg-surface-base">
      <AvatarFallback className={spec.tint ? TINT[spec.tint] : undefined}>
        {spec.initial || <Bot className="size-[var(--icon-xs)]" strokeWidth={1.75} aria-hidden />}
      </AvatarFallback>
      {spec.status === "active" ? <AvatarBadge className="right-0 bottom-0 animate-pulse bg-action motion-reduce:animate-none" /> : null}
      {spec.status === "danger" ? <AvatarBadge className="right-0 bottom-0 bg-status-danger" /> : null}
    </Avatar>
  );
}

/** Compact trigger in the nested Composer Header Bar that opens the Subagents slot: an avatar group, no text. */
export function SubagentsHeaderButton({ summary, runs, onOpen }: SubagentsHeaderButtonProps) {
  if (summary.total <= 0) return null;
  const failed = failedCount(runs);
  const ariaLabel = subagentAriaLabel(summary, failed);
  const group = buildSubagentAvatars(runs, summary.total, summary.activeCount);

  return (
    <Tooltip content={subagentTooltip(summary, failed)} side="bottom" align="start" className="max-w-[20rem]">
      <button
        type="button"
        data-part="composer-subagents-button"
        onClick={onOpen}
        aria-label={ariaLabel}
        className={cn(
          "kit-focus-ring kit-pressable flex min-h-[28px] shrink-0 cursor-pointer items-center rounded-md px-xs py-0.5",
          "transition-colors hover:bg-hover-wash",
        )}
      >
        <AvatarGroup aria-hidden className="-space-x-1">
          {group.avatars.map((spec) => (
            <SubagentAvatar key={spec.key} spec={spec} />
          ))}
          {group.overflow > 0 ? <AvatarGroupCount>{group.overflowLabel}</AvatarGroupCount> : null}
        </AvatarGroup>
      </button>
    </Tooltip>
  );
}
