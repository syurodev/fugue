// One work item row (task-hub §8.1): status icon, key, title, then the
// running-agent count, PR badge with CI color, checklist progress and the
// update time. New rows fade in and open their height (ui-kit §3.7) through
// the kit's global `data-enter` animation.

import { Bot, GitPullRequest } from "lucide-react";
import { useLayoutEffect, useRef } from "react";
import { cn } from "../../../kit";
import type { WorkItemDetailVM, WorkItemPullRequestVM, WorkItemSummaryVM } from "../../data";
import { StatusIcon } from "./StatusIcon";
import type { ChecklistProgress, DisplayState } from "./workitemsModel";
import { checklistProgressOf, isSnapshotStale, updatedAtLabel } from "./workitemsModel";

const CI_TONES: Readonly<Record<WorkItemPullRequestVM["combinedCI"], string>> = {
  none: "bg-line-rest",
  success: "bg-status-success",
  pending: "bg-status-warning",
  failure: "bg-status-danger",
};

export function prBadgeOf(pr: WorkItemPullRequestVM): { readonly label: string; readonly dotClass: string } {
  return { label: `#${pr.number}`, dotClass: CI_TONES[pr.combinedCI] };
}

export interface WorkItemRowProps {
  readonly item: WorkItemSummaryVM;
  readonly detail: WorkItemDetailVM | undefined;
  readonly runningAgents: number;
  readonly display: DisplayState;
  readonly selected: boolean;
  /** True when the row joined after the list's first paint: it fades in and opens its height. */
  readonly animate?: boolean;
  readonly onSelect: () => void;
  readonly onOpen: () => void;
}

export function WorkItemRow({ item, detail, runningAgents, display, selected, animate = false, onSelect, onOpen }: WorkItemRowProps) {
  const contentRef = useRef<HTMLDivElement | null>(null);
  useLayoutEffect(() => {
    const el = contentRef.current;
    if (!el || !animate) return;
    el.setAttribute("data-enter", "0");
    const done = () => el.removeAttribute("data-enter");
    el.addEventListener("animationend", done, { once: true });
    el.addEventListener("animationcancel", done, { once: true });
  }, [animate]);
  const progress: ChecklistProgress | null = display.columns.checklist ? checklistProgressOf(detail) : null;
  const pr = display.columns.prs ? item.pullRequests[0] : undefined;
  const stale = isSnapshotStale(item.snapshot?.fetchedAtMs, Date.now());
  return (
    <li
      aria-current={selected || undefined}
      data-testid="workitem-row"
      data-item-id={item.itemId}
      data-item-key={item.key}
      onClick={onSelect}
      onDoubleClick={onOpen}
      onKeyDown={(event) => {
        if (event.key === "Enter") onOpen();
      }}
      className="cursor-default select-none"
    >
      <div
        ref={contentRef}
        className={cn(
          "flex h-[var(--tab-height)] items-center gap-sm px-md transition-colors duration-[var(--duration-snappy)]",
          selected ? "bg-selected-wash" : "hover:bg-hover-wash",
        )}
      >
        <StatusIcon category={item.statusCategory} />
        <span className="shrink-0 font-mono text-code-small text-fg-muted">{item.key}</span>
        <span className={cn("min-w-0 flex-1 truncate text-small", item.title === "" ? "text-fg-subtle" : "text-fg")}>
          {item.title === "" ? "Sealed title" : item.title}
        </span>
        {display.columns.agents && runningAgents > 0 ? (
          <span
            className="flex shrink-0 items-center gap-xxs text-caption text-status-info"
            title={`${runningAgents} running session${runningAgents === 1 ? "" : "s"}`}
          >
            <Bot className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />
            <span className="kit-tabular">{runningAgents}</span>
          </span>
        ) : null}
        {pr ? (
          <span
            className="flex shrink-0 items-center gap-xxs rounded-full bg-fill-soft px-md py-0 text-caption text-fg-muted"
            title={pr.title === "" ? `${pr.repo} #${pr.number}` : `${pr.repo} #${pr.number} · ${pr.title}`}
          >
            <GitPullRequest className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />
            <span className="kit-tabular font-mono">#{pr.number}</span>
            <span aria-hidden className={cn("inline-block size-1.5 rounded-full", prBadgeOf(pr).dotClass)} />
          </span>
        ) : null}
        {progress && progress.total > 0 ? (
          <span className="shrink-0 kit-tabular text-caption text-fg-muted" title={`${progress.done} of ${progress.total} checklist steps done`}>
            {progress.done}/{progress.total}
          </span>
        ) : null}
        {display.columns.updated ? (
          <span className={cn("flex shrink-0 items-center gap-xxs text-caption", stale ? "text-fg-muted" : "text-fg-subtle")}>
            {updatedAtLabel(item, Date.now())}
            {stale ? (
              <span className="rounded-xs bg-fill-soft px-1 py-0 text-caption text-fg-muted" data-testid="workitem-stale">
                stale
              </span>
            ) : null}
          </span>
        ) : null}
      </div>
    </li>
  );
}
