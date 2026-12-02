import { useMemo } from "react";
import { Badge, EmptyState, VirtualList } from "../../../kit";
import { type ChannelLineVM, kindTag, senderLabel, type TeamViewVM, useTeamChannel } from "../../data";
import { formatClock, toneStatus } from "./teamText";

/** Lines that are the team's own events, not conversation. */
const CONVERSATION = new Set(["", "message", "send"]);

export interface EventsTabProps {
  readonly teamId: string;
  readonly view: TeamViewVM;
  readonly onOpenAgent: (taskId: string) => void;
}

/** The Events tab: retries, rate limits, failures, questions and results, newest first. The text is the host's and is drawn as text. */
export function EventsTab({ teamId, view, onOpenAgent }: EventsTabProps) {
  const { lines } = useTeamChannel(teamId);
  const byTask = useMemo(() => new Map(view.tasks.map((t) => [t.taskId, t])), [view.tasks]);
  const events = useMemo(() => lines.filter((l) => !CONVERSATION.has(l.kind)).reverse(), [lines]);
  if (events.length === 0) return <EmptyState title="No events yet" description="Retries, failures and questions from the agents appear here." />;
  return (
    <VirtualList
      ariaLabel="Team events"
      items={events}
      getItemKey={(l: ChannelLineVM) => `e${l.channelSeq}`}
      estimateSize={() => 36}
      layout="full"
      renderItem={(line: ChannelLineVM) => {
        const tag = kindTag(line.kind);
        const status = tag ? toneStatus(tag.tone) : null;
        return (
          <button
            type="button"
            data-part="event-row"
            data-kind={line.kind}
            className="grid w-full grid-cols-[3rem_8rem_minmax(0,1fr)_5rem] items-center gap-sm border-t border-border-subtle px-md py-xs text-left hover:bg-hover-wash"
            onClick={() => line.senderTaskId !== "" && onOpenAgent(line.senderTaskId)}
          >
            <span className="font-mono text-caption text-fg-muted">{formatClock(line.createdAtMs)}</span>
            <span className="truncate text-label text-fg">{senderLabel(line, byTask)}</span>
            <span className="truncate text-small text-fg-muted">{line.content === "" ? "Sealed while the vault is locked." : line.content}</span>
            {tag ? (
              status ? (
                <Badge variant="status" status={status}>
                  {tag.text}
                </Badge>
              ) : (
                <Badge>{tag.text}</Badge>
              )
            ) : null}
          </button>
        );
      }}
    />
  );
}
