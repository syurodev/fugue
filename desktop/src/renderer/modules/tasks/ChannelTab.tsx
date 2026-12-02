import { useCallback, useMemo, useState } from "react";
import { Badge, Button, Chip } from "../../../kit";
import {
  channelThreads,
  matchesThreadFilter,
  modelChannel,
  roleName,
  type TeamViewVM,
  type ThreadFilter,
  threadStatus,
  useReadCursor,
  useTeamChannel,
} from "../../data";
import { ChannelPane } from "./ChannelPane";
import { toneStatus } from "./teamText";

const FILTERS: readonly { readonly id: ThreadFilter; readonly label: string }[] = [
  { id: "all", label: "All" },
  { id: "asking", label: "Needs you" },
  { id: "failed", label: "Failed" },
  { id: "running", label: "Running" },
];

export interface ChannelTabProps {
  readonly teamId: string;
  readonly view: TeamViewVM;
  /** A thread the board asks to open (from the tree or members tab). */
  readonly requestedThread: { readonly root: string; readonly nonce: number } | null;
  readonly onOpenInbox: (request: string) => void;
}

/** The Channel tab: the thread list on the left, the open thread or the general channel on the right. */
export function ChannelTab({ teamId, view, requestedThread, onOpenInbox }: ChannelTabProps) {
  const { lines, historyEnd, isLoadingOlder, loadOlder } = useTeamChannel(teamId);
  const cursor = useReadCursor(teamId);
  const [thread, setThread] = useState("");
  const [seenRequest, setSeenRequest] = useState(requestedThread?.nonce ?? 0);
  const [filter, setFilter] = useState<ThreadFilter>("all");
  const [drafts, setDrafts] = useState<Readonly<Record<string, string>>>({});
  const [jump, setJump] = useState<{ readonly seq: number; readonly nonce: number } | null>(null);

  // A request from another tab opens its thread once; state adjusted during render, not in an effect.
  if (requestedThread && requestedThread.nonce !== seenRequest) {
    setSeenRequest(requestedThread.nonce);
    setThread(requestedThread.root);
  }

  const threads = useMemo(() => channelThreads(view.tasks), [view.tasks]);
  const all = useMemo(() => modelChannel(lines, view.tasks, cursor.positions, ""), [lines, view.tasks, cursor.positions]);
  const model = useMemo(
    () => (thread === "" ? all : modelChannel(lines, view.tasks, cursor.positions, thread)),
    [thread, all, lines, view.tasks, cursor.positions],
  );
  const shown = threads.filter((t) => matchesThreadFilter(filter, t.node.state));
  const locked = view.vaultLocked;

  const onSeen = useCallback((open: string, seq: number) => cursor.advance(all.bySeq.get(seq)?.threadRoot ?? open, seq), [cursor, all.bySeq]);
  const onJump = useCallback(
    (seq: number) => {
      const line = all.bySeq.get(seq);
      if (!line) return;
      setThread((open) => (open !== "" && line.threadRoot !== open ? line.threadRoot : open));
      setJump((prev) => ({ seq, nonce: (prev?.nonce ?? 0) + 1 }));
    },
    [all.bySeq],
  );
  const onDraft = useCallback((text: string) => setDrafts((d) => ({ ...d, [thread]: text })), [thread]);

  const open = thread === "" ? undefined : threads.find((t) => t.id === thread);
  const label = open ? `Message ${roleName(open.node)}…` : "Message the team… use @ to address an agent";
  const ended = view.summary.state !== "" && view.summary.state !== "active" && view.summary.state !== "running" && view.summary.state !== "waiting";

  return (
    <div className="flex min-h-0 flex-1" data-part="channel-tab">
      <nav aria-label="Threads" className="flex w-60 shrink-0 flex-col gap-xs overflow-auto border-r border-border p-sm" data-part="thread-list">
        <div className="flex flex-wrap gap-xs">
          {FILTERS.map((f) => (
            <Chip key={f.id} label={f.label} active={filter === f.id} onClick={() => setFilter(f.id)} />
          ))}
        </div>
        <ThreadItem id="" title="General" selected={thread === ""} unread={all.unread.get("") ?? 0} tone="neutral" onSelect={setThread} />
        {shown.map((t) => (
          <ThreadItem
            key={t.id}
            id={t.id}
            title={roleName(t.node)}
            subtitle={threadStatus(t.node.state).label}
            depth={t.depth}
            selected={thread === t.id}
            unread={all.unread.get(t.id) ?? 0}
            tone={threadStatus(t.node.state).tone}
            onSelect={setThread}
          />
        ))}
      </nav>
      <div className="flex min-w-0 flex-1 flex-col">
        {thread === "" ? null : (
          <div className="flex items-center gap-sm border-b border-border px-md py-xs">
            <Button size="xs" variant="ghost" onClick={() => setThread("")}>
              ‹ General
            </Button>
            <span className="truncate text-label text-fg">{open ? roleName(open.node) : thread}</span>
          </div>
        )}
        <ChannelPane
          key={thread}
          teamId={teamId}
          thread={thread}
          threads={threads}
          model={model}
          openedAt={cursor.positions[thread] ?? 0}
          locked={locked}
          jump={jump}
          draft={drafts[thread] ?? ""}
          historyEnd={historyEnd}
          isLoadingOlder={isLoadingOlder}
          composerLabel={ended ? "This team has ended" : label}
          onDraft={onDraft}
          onSeen={onSeen}
          onJump={onJump}
          onOpenThread={setThread}
          onOpenInbox={onOpenInbox}
          onLoadOlder={loadOlder}
        />
      </div>
    </div>
  );
}

interface ThreadItemProps {
  readonly id: string;
  readonly title: string;
  readonly subtitle?: string;
  readonly depth?: number;
  readonly selected: boolean;
  readonly unread: number;
  readonly tone: "info" | "success" | "warning" | "danger" | "neutral";
  readonly onSelect: (id: string) => void;
}

function ThreadItem({ id, title, subtitle, depth = 0, selected, unread, tone, onSelect }: ThreadItemProps) {
  const status = toneStatus(tone);
  return (
    <button
      type="button"
      data-part="thread-item"
      data-thread={id}
      aria-current={selected ? "true" : undefined}
      onClick={() => onSelect(id)}
      style={{ paddingLeft: `calc(var(--space-sm) + ${depth} * var(--space-md))` }}
      className={`flex items-center gap-sm rounded-md py-xs pr-sm text-left ${selected ? "bg-selected-wash" : "hover:bg-hover-wash"}`}
    >
      <span aria-hidden className={`size-2 shrink-0 rounded-full ${status ? `bg-status-${status}` : "bg-icon-muted"}`} />
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-label text-fg">{title}</span>
        {subtitle ? <span className="truncate text-caption text-fg-muted">{subtitle}</span> : null}
      </span>
      {unread > 0 ? (
        <Badge variant="status" status="info">
          {unread}
        </Badge>
      ) : null}
    </button>
  );
}
