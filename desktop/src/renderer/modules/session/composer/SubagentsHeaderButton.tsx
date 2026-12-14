import { Bot } from "lucide-react";
import { Avatar, AvatarBadge, AvatarFallback, AvatarGroup, AvatarGroupCount, cn, Tooltip } from "../../../../kit";
import type { SubagentHeaderSummary, SubagentRun } from "../transcript/subagentSlotModel";
import { buildSubagentAvatars, type SubagentAvatarSpec, type SubagentTint, subagentTooltip } from "./subagentAvatarModel";

export interface SubagentsHeaderButtonProps {
  readonly summary: SubagentHeaderSummary;
  /** The runs behind the summary, in the summary's order; the avatars follow it. */
  readonly runs: readonly SubagentRun[];
  readonly onOpen: () => void;
}

// Static class names so Tailwind sees them; every pair is an existing tone token.
const TINT: Record<SubagentTint, string> = {
  red: "bg-tone-red-bg text-tone-red-fg",
  orange: "bg-tone-orange-bg text-tone-orange-fg",
  yellow: "bg-tone-yellow-bg text-tone-yellow-fg",
  green: "bg-tone-green-bg text-tone-green-fg",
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
      {spec.status === "active" ? <AvatarBadge className="animate-pulse bg-action motion-reduce:animate-none" /> : null}
      {spec.status === "danger" ? <AvatarBadge className="bg-status-danger" /> : null}
    </Avatar>
  );
}

/** Compact trigger in the nested Composer Header Bar that opens the Subagents slot: an avatar group, no text. */
export function SubagentsHeaderButton({ summary, runs, onOpen }: SubagentsHeaderButtonProps) {
  if (summary.total <= 0) return null;
  const active = summary.activeCount > 0;
  const ariaLabel = active
    ? `${summary.activeCount} running ${summary.activeCount === 1 ? "subagent" : "subagents"}, ${summary.total} total. Open subagents`
    : `${summary.total} ${summary.total === 1 ? "subagent" : "subagents"}. Open subagents`;
  const group = buildSubagentAvatars(runs, summary.total);

  return (
    <Tooltip content={subagentTooltip(summary)} side="bottom">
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
        <AvatarGroup aria-hidden>
          {group.avatars.map((spec) => (
            <SubagentAvatar key={spec.key} spec={spec} />
          ))}
          {group.overflow > 0 ? <AvatarGroupCount>+{group.overflow}</AvatarGroupCount> : null}
        </AvatarGroup>
      </button>
    </Tooltip>
  );
}
