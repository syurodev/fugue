import { ExternalLink, Users } from "lucide-react";
import { Badge, Button, cn, PanelCard } from "../../../kit";
import type { PendingInteractionVM, SessionSummaryVM } from "../../data";

export interface InboxProposalRowProps {
  readonly item: PendingInteractionVM;
  readonly session?: SessionSummaryVM;
  readonly selected?: boolean;
  readonly onSelect: () => void;
  readonly onOpenSession: () => void;
}

/**
 * Compact placeholder row for `fugue_team_propose` requests (full proposal tree belongs to FUG-147).
 */
export function InboxProposalRow({ item, session, selected = false, onSelect, onOpenSession }: InboxProposalRowProps) {
  const sourceLabel = session?.model ? `${session.vendor} · ${session.model} (${item.sessionId})` : `session ${item.sessionId}`;

  return (
    <section aria-label={`Team proposal from ${sourceLabel}`} data-part="inbox-proposal-row" onPointerDown={onSelect} onFocus={onSelect}>
      <PanelCard className={cn(selected && "border-border ring-1 ring-border")}>
        <div className="flex flex-wrap items-center justify-between gap-md">
          <div className="flex min-w-0 flex-1 flex-col gap-xs">
            <div className="flex flex-wrap items-center gap-sm">
              <Users className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
              <Badge variant="status" status="info">
                Team proposal
              </Badge>
              {item.envTag ? (
                <Badge variant="env" env={item.envTag}>
                  {item.envTag}
                </Badge>
              ) : null}
              <span className="truncate text-label text-fg">{item.summary || "Team proposal"}</span>
            </div>
            <span className="truncate text-caption text-fg-muted">
              {sourceLabel} · request {item.requestId}
            </span>
          </div>

          <Button size="xs" variant="secondary" icon={<ExternalLink className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />} onClick={onOpenSession}>
            Open session
          </Button>
        </div>
      </PanelCard>
    </section>
  );
}
