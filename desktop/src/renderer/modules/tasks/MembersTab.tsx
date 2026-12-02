import { memo, useMemo } from "react";
import { Badge, EmptyState } from "../../../kit";
import { type ChannelLineVM, memberRows, roleName, stateBadge, type TaskNodeVM, type TeamViewVM, useTeamChannel } from "../../data";
import { StateBadge } from "./TeamBadge";

export interface MembersTabProps {
  readonly view: TeamViewVM;
  readonly teamId: string;
  readonly onOpenAgent: (taskId: string) => void;
  readonly onOpenThread: (root: string) => void;
}

/** The Members tab: one row per agent with its state, newest line and the last line sent to it. */
export function MembersTab({ view, teamId, onOpenAgent, onOpenThread }: MembersTabProps) {
  const { lines } = useTeamChannel(teamId);
  const rows = useMemo(() => memberRows(view.tasks, lines), [view.tasks, lines]);
  if (rows.length === 0) return <EmptyState title="No members yet" description="Agents are listed here once the team starts." />;
  return (
    <ul className="m-0 flex min-h-0 flex-1 list-none flex-col gap-xs overflow-auto p-md" data-part="members-list">
      {rows.map((r) => (
        <MemberItem key={r.node.taskId} node={r.node} latest={r.latest} receivedSeq={r.receivedSeq} onOpenAgent={onOpenAgent} onOpenThread={onOpenThread} />
      ))}
    </ul>
  );
}

interface MemberItemProps {
  readonly node: TaskNodeVM;
  readonly latest: ChannelLineVM | undefined;
  readonly receivedSeq: number;
  readonly onOpenAgent: (taskId: string) => void;
  readonly onOpenThread: (root: string) => void;
}

const MemberItem = memo(function MemberItem({ node, latest, receivedSeq, onOpenAgent, onOpenThread }: MemberItemProps) {
  return (
    <li data-part="member-row" className="flex items-center gap-sm rounded-lg border border-border-subtle p-sm">
      <button type="button" className="flex min-w-0 flex-1 flex-col text-left" onClick={() => onOpenAgent(node.taskId)}>
        <span className="truncate text-label text-fg">{roleName(node)}</span>
        <span className="truncate text-small text-fg-muted">{latest ? latest.content : node.goal}</span>
      </button>
      {receivedSeq > 0 ? <Badge code>{`to #${receivedSeq}`}</Badge> : null}
      <button type="button" className="text-small text-action" onClick={() => onOpenThread(node.taskId)}>
        Thread
      </button>
      <StateBadge style={stateBadge(node.state)} />
    </li>
  );
});
