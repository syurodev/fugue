import { CircleCheck, CircleDashed, CircleDot } from "lucide-react";
import { type ReactNode, useState } from "react";
import { CodeBlock, cn, LONG_BLOCK_LINES, ShadcnTabs, ShadcnTabsContent, ShadcnTabsList, ShadcnTabsTrigger } from "../../../../../kit";
import { formatCountdown, useWorkItems, type WorkItemStatusCategoryVM } from "../../../../data";
import { useSlotActions } from "../../../../slot";
import { type JiraIssueCard, jiraCardOf } from "./jiraIssue";
import { parseJsonPayload } from "./parsers";
import type { ToolResultContext, ToolResultRenderer } from "./types";

const ICONS: Readonly<Record<WorkItemStatusCategoryVM, typeof CircleDashed>> = { todo: CircleDashed, in_progress: CircleDot, done: CircleCheck };
const TONES: Readonly<Record<WorkItemStatusCategoryVM, string>> = { todo: "text-fg-muted", in_progress: "text-status-info", done: "text-status-success" };

/** The read time as the task hub words it: "3m ago". Empty when the result carries no time. */
export function readTimeLabel(atMs: number | undefined, nowMs: number): string {
  return atMs === undefined ? "" : `read ${formatCountdown(atMs - nowMs)}`;
}

export interface JiraTaskCardViewProps {
  readonly card: JiraIssueCard;
  readonly readLabel: string;
  /** Absent while the issue is not a work item of the hub yet: the card is then not a button. */
  readonly onOpen?: () => void;
}

/** The compact card: status-category icon, key, status name, title and read time. */
export function JiraTaskCardView({ card, readLabel, onOpen }: JiraTaskCardViewProps) {
  const Icon = ICONS[card.statusCategory];
  const body = (
    <>
      <Icon className={cn("size-[var(--icon-sm)] shrink-0", TONES[card.statusCategory])} strokeWidth={1.5} aria-hidden />
      <span className="shrink-0 font-mono text-code-small text-fg" data-part="task-card-key">
        {card.key}
      </span>
      <span className="shrink-0 text-small text-fg-muted" data-part="task-card-status">
        {card.statusName}
      </span>
      <span className="min-w-0 flex-1 truncate text-body text-fg" data-part="task-card-title">
        {card.title}
      </span>
      {readLabel ? (
        <span className="shrink-0 text-caption text-fg-subtle" data-part="task-card-read">
          {readLabel}
        </span>
      ) : null}
    </>
  );
  const shell = "flex min-h-[var(--control-md)] w-full min-w-0 items-center gap-sm rounded-md border border-border-subtle bg-canvas-bg px-md py-xs text-left";
  if (!onOpen)
    return (
      <div data-testid="task-card" className={shell}>
        {body}
      </div>
    );
  return (
    <button
      type="button"
      data-testid="task-card"
      aria-label={`Open ${card.key}: ${card.title}`}
      onClick={onOpen}
      className={cn(shell, "kit-focus-ring cursor-pointer transition-colors hover:bg-hover-wash active:bg-pressed-wash")}
    >
      {body}
    </button>
  );
}

function JiraTaskCard({ card, ctx }: { readonly card: JiraIssueCard; readonly ctx: ToolResultContext }) {
  const [mode, setMode] = useState<"card" | "raw">("card");
  const actions = useSlotActions();
  const items = useWorkItems({});
  const item = items.data?.find((entry) => entry.key === card.key);
  const rawIsJson = parseJsonPayload(ctx.text).ok;
  return (
    <div className="min-w-0" data-part="jira-task-card">
      <ShadcnTabs value={mode} onValueChange={(next) => setMode(next === "raw" ? "raw" : "card")} className="gap-0">
        <div className="flex items-start gap-sm">
          <div className="min-w-0 flex-1">
            <ShadcnTabsContent value="card">
              <JiraTaskCardView
                card={card}
                readLabel={readTimeLabel(ctx.atMs, Date.now())}
                onOpen={
                  item ? () => actions.openInNewSlot({ kind: "workitems", title: item.key, subtitle: item.title || undefined, itemId: item.itemId }) : undefined
                }
              />
            </ShadcnTabsContent>
            <ShadcnTabsContent value="raw">
              <CodeBlock filename={`${card.key}`} language={rawIsJson ? "json" : "text"} code={ctx.text} showLineNumbers={false} maxLines={LONG_BLOCK_LINES} />
            </ShadcnTabsContent>
          </div>
          <ShadcnTabsList className="h-7">
            <ShadcnTabsTrigger value="card" className="px-2 text-xs">
              Card
            </ShadcnTabsTrigger>
            <ShadcnTabsTrigger value="raw" className="px-2 text-xs">
              Raw
            </ShadcnTabsTrigger>
          </ShadcnTabsList>
        </div>
      </ShadcnTabs>
    </div>
  );
}

/** Module renderer: a finished Jira issue read becomes a task card, with the raw output one toggle away. */
export const jiraTaskCardRenderer: ToolResultRenderer = {
  id: "workitems.jira-task-card",
  priority: "module",
  match: (ctx: ToolResultContext): boolean => jiraCardOf(ctx) !== null,
  render(ctx: ToolResultContext): ReactNode {
    const card = jiraCardOf(ctx);
    return card ? <JiraTaskCard card={card} ctx={ctx} /> : null;
  },
};
