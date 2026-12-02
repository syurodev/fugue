import { Bot, ExternalLink, User } from "lucide-react";
import { memo, type ReactNode } from "react";
import { Badge, Button, CodeBlock } from "../../../kit";
import { type ChannelLineVM, kindTag, sequenceLabel } from "../../data";
import { parseMessage } from "./messageText";
import { formatClock, initialsOf, toneStatus } from "./teamText";

export interface MessageRowProps {
  readonly line: ChannelLineVM;
  readonly sender: string;
  readonly recipient: string;
  /** The vendor of the sending agent, shown on the avatar corner. */
  readonly vendor: string;
  /** Lines in this line's thread, shown as "N replies ›" in the general channel; 0 hides the link. */
  readonly replies: number;
  /** The `#n` numbers the text refers to that this view holds, so a chip only appears for a line that can be jumped to. */
  readonly knownRefs: ReadonlySet<number>;
  /** The line leads to an approval request: its id, or "". */
  readonly approvalRequest: string;
  readonly sealed: boolean;
  readonly observe: (el: HTMLElement | null) => void;
  readonly onJump: (seq: number) => void;
  readonly onOpenThread: (root: string) => void;
  readonly onOpenInbox: (request: string) => void;
}

/** One chat row (desktop-app §5.2). Memoised on its props: a new line elsewhere does not draw it again. */
export const MessageRow = memo(function MessageRow({
  line,
  sender,
  recipient,
  vendor,
  replies,
  knownRefs,
  approvalRequest,
  sealed,
  observe,
  onJump,
  onOpenThread,
  onOpenInbox,
}: MessageRowProps) {
  const tag = kindTag(line.kind);
  const status = tag ? toneStatus(tag.tone) : null;
  const tinted = line.kind === "stall" ? "bg-tone-warning-bg" : line.kind === "failed" ? "bg-tone-danger-bg" : "";
  const isUser = line.senderKind === "user";
  return (
    <article
      ref={observe}
      data-part="channel-message"
      data-seq={line.channelSeq}
      data-kind={line.kind}
      aria-label={`${sender} #${line.channelSeq}`}
      className={`flex gap-md rounded-md px-md py-sm ${tinted}`}
    >
      <div className="relative mt-xxs flex size-8 shrink-0 items-center justify-center rounded-full bg-fill-soft text-caption font-medium text-fg" aria-hidden>
        {isUser ? (
          <User className="size-[var(--icon-sm)]" strokeWidth={1.5} />
        ) : line.senderKind === "agent" ? (
          initialsOf(sender)
        ) : (
          <Bot className="size-[var(--icon-sm)]" strokeWidth={1.5} />
        )}
        {vendor ? <span className="absolute -right-1 -bottom-1 rounded-full bg-bg px-xxs text-[9px] leading-3 text-fg-muted">{vendor.slice(0, 2)}</span> : null}
      </div>
      <div className="flex min-w-0 flex-1 flex-col gap-xxs">
        <div className="flex min-w-0 flex-wrap items-center gap-sm">
          <span className="text-label font-medium text-fg">{sender}</span>
          {recipient ? <span className="text-small text-fg-muted">{`→ ${recipient}`}</span> : null}
          <span className="text-caption text-fg-muted">{formatClock(line.createdAtMs)}</span>
          {tag ? (
            status ? (
              <Badge variant="status" status={status}>
                {tag.text}
              </Badge>
            ) : (
              <Badge>{tag.text}</Badge>
            )
          ) : null}
          <button
            type="button"
            data-part="channel-seq"
            className="ml-auto rounded-sm px-xs text-caption text-fg-muted hover:bg-fill-soft hover:text-fg"
            aria-label={`Jump to ${sequenceLabel(line.channelSeq)}`}
            onClick={() => onJump(line.channelSeq)}
          >
            {sequenceLabel(line.channelSeq)}
          </button>
        </div>
        {sealed ? (
          <p className="m-0 text-small text-fg-muted">Sealed while the vault is locked.</p>
        ) : (
          <MessageBody text={line.content} knownRefs={knownRefs} onJump={onJump} />
        )}
        {replies > 0 || approvalRequest !== "" ? (
          <div className="flex flex-wrap items-center gap-sm pt-xxs">
            {replies > 0 && line.threadRoot !== "" ? (
              <Button size="xs" variant="ghost" onClick={() => onOpenThread(line.threadRoot)}>
                {replies === 1 ? "1 reply ›" : `${replies} replies ›`}
              </Button>
            ) : null}
            {approvalRequest !== "" ? (
              <Button
                size="xs"
                variant="secondary"
                icon={<ExternalLink className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />}
                onClick={() => onOpenInbox(approvalRequest)}
              >
                Open in Inbox
              </Button>
            ) : null}
          </div>
        ) : null}
      </div>
    </article>
  );
});

function MessageBody({ text, knownRefs, onJump }: { readonly text: string; readonly knownRefs: ReadonlySet<number>; readonly onJump: (seq: number) => void }) {
  const blocks: ReactNode[] = [];
  let inline: ReactNode[] = [];
  const flush = (at: number) => {
    if (inline.length > 0)
      blocks.push(
        <p key={`p${at}`} className="m-0 whitespace-pre-wrap break-words">
          {inline}
        </p>,
      );
    inline = [];
  };
  parseMessage(text).forEach((s, i) => {
    const key = `${i}:${s.kind}`;
    if (s.kind === "fence") {
      flush(i);
      blocks.push(<CodeBlock key={key} code={s.text} language={s.language || undefined} maxLines={20} />);
    } else if (s.kind === "text") inline.push(<span key={key}>{s.text}</span>);
    else if (s.kind === "code")
      inline.push(
        <code key={key} className="rounded-sm bg-fill-soft px-xs font-mono text-small">
          {s.text}
        </code>,
      );
    else if (knownRefs.has(s.seq))
      inline.push(
        <button
          key={key}
          type="button"
          data-part="channel-ref"
          className="mx-xxs rounded-sm bg-fill-soft px-xs text-small text-fg hover:bg-selected-wash"
          onClick={() => onJump(s.seq)}
        >
          {`#${s.seq}`}
        </button>,
      );
    else inline.push(<span key={key}>{`#${s.seq}`}</span>);
  });
  flush(Number.MAX_SAFE_INTEGER);
  return (
    <div className="flex min-w-0 flex-col gap-xs text-body text-fg" data-part="channel-body">
      {blocks}
    </div>
  );
}
