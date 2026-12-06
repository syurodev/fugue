import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Banner, Button, PromptComposer, VirtualList } from "../../../kit";
import {
  applyMention,
  approvalRequestOf,
  CHANNEL_POST_MAX_BYTES,
  type ChannelLineVM,
  type ChannelModel,
  type ChannelThread,
  channelReferences,
  firstUnreadIndex,
  mentionSuggestions,
  messageTarget,
  recipientLabel,
  roleName,
  senderLabel,
  trailingMention,
  usePostChannelMessage,
} from "../../data";
import { MessageRow } from "./MessageRow";
import { failureText, POST_TOO_LARGE } from "./teamText";

type Row = { readonly kind: "line"; readonly line: ChannelLineVM } | { readonly kind: "divider" };

const rowKey = (row: Row): string => (row.kind === "divider" ? "divider" : `l${row.line.channelSeq}`);

/** The key a jump to line `#n` scrolls to. */
export const lineKey = (seq: number): string => `l${seq}`;

const encoder = new TextEncoder();

/** Reports a row as seen when most of it is on screen. */
function useSeenObserver(onSeen: (seq: number) => void): (el: HTMLElement | null) => void {
  const observer = useRef<IntersectionObserver | null>(null);
  const callback = useRef(onSeen);
  callback.current = onSeen;
  useEffect(() => {
    if (typeof IntersectionObserver === "undefined") return undefined;
    const seen = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (!entry.isIntersecting) continue;
          const seq = Number.parseInt((entry.target as HTMLElement).dataset.seq ?? "", 10);
          if (Number.isSafeInteger(seq) && seq > 0) callback.current(seq);
        }
      },
      { threshold: 0.6 },
    );
    observer.current = seen;
    return () => {
      seen.disconnect();
      observer.current = null;
    };
  }, []);
  return useCallback((el: HTMLElement | null) => {
    if (el) observer.current?.observe(el);
  }, []);
}

export interface ChannelPaneProps {
  readonly teamId: string;
  /** The thread's root task id, or "" for the general channel. */
  readonly thread: string;
  readonly threads: readonly ChannelThread[];
  readonly model: ChannelModel;
  /** The newest `#n` the user had seen in this thread when it was opened; the "new messages" bar goes after it. */
  readonly openedAt: number;
  readonly locked: boolean;
  /** A direct recipient (agent detail): no mention is needed. */
  readonly direct?: string;
  /** Asks for the line `#n`; the nonce makes the same line scrollable twice. */
  readonly jump: { readonly seq: number; readonly nonce: number } | null;
  readonly draft: string;
  readonly historyEnd: boolean;
  readonly isLoadingOlder: boolean;
  readonly composerLabel: string;
  readonly onDraft: (text: string) => void;
  readonly onSeen: (thread: string, seq: number) => void;
  readonly onJump: (seq: number) => void;
  readonly onOpenThread: (root: string) => void;
  readonly onOpenInbox: (request: string) => void;
  readonly onLoadOlder: () => void;
}

/** One thread of the channel, or the general channel: its messages and the box that writes into it. */
export function ChannelPane(props: ChannelPaneProps) {
  const { teamId, thread, threads, model, openedAt, locked, jump, historyEnd, isLoadingOlder, onSeen, onJump, onOpenThread, onOpenInbox, onLoadOlder } = props;
  const firstUnread = openedAt > 0 ? firstUnreadIndex(model.lines, openedAt) : -1;
  // The divider stays where the thread was when it opened, so it does not follow reading.
  const [dividerBefore] = useState(() => (firstUnread >= 0 ? (model.lines[firstUnread]?.channelSeq ?? 0) : 0));
  const rows = useMemo<readonly Row[]>(() => {
    const out: Row[] = [];
    for (const line of model.lines) {
      if (dividerBefore > 0 && line.channelSeq === dividerBefore) out.push({ kind: "divider" });
      out.push({ kind: "line", line });
    }
    return out;
  }, [model.lines, dividerBefore]);
  const [initialAnchor] = useState(() => (dividerBefore > 0 ? { key: "divider", nonce: 0 } : undefined));
  const anchor = jump && model.bySeq.has(jump.seq) ? { key: lineKey(jump.seq), nonce: jump.nonce } : initialAnchor;

  const observe = useSeenObserver(useCallback((seq: number) => onSeen(thread, seq), [onSeen, thread]));
  const vendorOf = useCallback(
    (line: ChannelLineVM) => (line.senderKind === "agent" ? (model.byTask.get(line.senderTaskId)?.vendor ?? "") : ""),
    [model.byTask],
  );

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col" data-part="channel-pane" data-thread={thread}>
      {historyEnd ? null : (
        <div className="flex justify-center py-xs">
          <Button size="xs" variant="ghost" busy={isLoadingOlder} onClick={onLoadOlder}>
            Load older messages
          </Button>
        </div>
      )}
      <div className="min-h-0 flex-1 pb-lg" data-part="channel-feed">
        {rows.length === 0 ? (
          <p className="m-0 p-lg text-small text-fg-muted" data-part="channel-empty">
            {locked ? "Messages are sealed while the vault is locked." : "No messages yet."}
          </p>
        ) : (
          <VirtualList
            ariaLabel={thread === "" ? "General channel messages" : "Thread messages"}
            items={rows}
            getItemKey={rowKey}
            estimateSize={() => 72}
            layout="full"
            followBottom
            onReachStart={historyEnd ? undefined : onLoadOlder}
            anchorRequest={anchor}
            renderItem={(row) =>
              row.kind === "divider" ? (
                <div data-part="channel-new-divider" className="flex items-center gap-sm px-md py-xs text-caption text-status-info">
                  <span className="h-px flex-1 bg-status-info" />
                  <span>new messages</span>
                  <span className="h-px flex-1 bg-status-info" />
                </div>
              ) : (
                <MessageRow
                  line={row.line}
                  sender={senderLabel(row.line, model.byTask)}
                  recipient={recipientLabel(row.line, model.byTask)}
                  vendor={vendorOf(row.line)}
                  replies={thread === "" ? (model.replies.get(row.line.threadRoot) ?? 0) : 0}
                  knownRefs={knownRefsOf(row.line.content, model)}
                  approvalRequest={approvalRequestOf(row.line)}
                  sealed={locked && row.line.content === ""}
                  observe={observe}
                  onJump={onJump}
                  onOpenThread={onOpenThread}
                  onOpenInbox={onOpenInbox}
                />
              )
            }
          />
        )}
      </div>
      <ChannelComposer
        teamId={teamId}
        thread={thread}
        threads={threads}
        locked={locked}
        direct={props.direct}
        draft={props.draft}
        label={props.composerLabel}
        onDraft={props.onDraft}
      />
    </div>
  );
}

const NO_REFS: ReadonlySet<number> = new Set();

function knownRefsOf(text: string, model: ChannelModel): ReadonlySet<number> {
  const refs = channelReferences(text);
  if (refs.length === 0) return NO_REFS;
  return new Set(refs.filter((n) => model.bySeq.has(n)));
}

export interface ComposerProps {
  readonly teamId: string;
  readonly thread: string;
  readonly threads: readonly ChannelThread[];
  readonly locked: boolean;
  readonly direct: string | undefined;
  readonly draft: string;
  readonly label: string;
  readonly onDraft: (text: string) => void;
}

/** The message box: `@` offers the members, Enter sends, Shift+Enter breaks the line (the kit composer). */
export function ChannelComposer({ teamId, thread, threads, locked, direct, draft, label, onDraft }: ComposerProps) {
  const post = usePostChannelMessage();
  const [error, setError] = useState("");
  const [active, setActive] = useState(0);
  const mention = direct ? null : trailingMention(draft);
  const options = useMemo(() => (mention ? mentionSuggestions(mention.query, threads).filter((t) => t.node.state !== "") : []), [mention, threads]);
  const open = mention !== null && options.length > 0;
  const selected = Math.min(active, Math.max(options.length - 1, 0));

  const pick = (index: number) => {
    const chosen = options[index];
    if (!chosen) return;
    onDraft(applyMention(draft, chosen.node));
    setActive(0);
  };

  const submit = async (value: string) => {
    const text = value.trim();
    if (text === "" || locked) return;
    if (encoder.encode(text).byteLength > CHANNEL_POST_MAX_BYTES) {
      setError(POST_TOO_LARGE);
      return;
    }
    const target = direct ? { toTaskId: direct, problem: "" } : messageTarget(text, threads);
    if (target.problem) {
      setError(target.problem);
      return;
    }
    setError("");
    const result = await post.run({ teamId, threadTaskId: thread, toTaskId: target.toTaskId, text });
    if (result.ok) onDraft("");
    else setError(failureText(result.error));
  };

  return (
    <div className="flex flex-col gap-xs border-t border-border p-md" data-part="channel-composer">
      {open ? (
        <ul
          aria-label="Members"
          data-part="mention-list"
          className="m-0 flex max-h-40 list-none flex-col overflow-auto rounded-md border border-border bg-fill-soft p-xxs"
        >
          {options.map((t, i) => (
            <li key={t.id} aria-current={i === selected ? "true" : undefined}>
              <button
                type="button"
                className={`flex w-full items-center gap-sm rounded-sm px-sm py-xs text-left text-small ${i === selected ? "bg-selected-wash" : ""}`}
                onMouseDown={(event) => {
                  event.preventDefault();
                  pick(i);
                }}
              >
                <span className="text-label text-fg">{roleName(t.node)}</span>
                <span className="truncate text-caption text-fg-muted">{t.node.goal}</span>
              </button>
            </li>
          ))}
        </ul>
      ) : null}
      {locked ? <Banner kind="warning" message="The vault is locked. Unlock it to send messages." /> : null}
      <PromptComposer
        value={draft}
        onValueChange={(v) => {
          onDraft(v);
          if (error) setError("");
        }}
        onSubmit={(v) => void submit(v)}
        placeholder={label}
        error={error || undefined}
        sending={post.isPending}
        disabled={locked}
        sendDisabled={locked || post.isPending || draft.trim() === ""}
        onTextKeyDown={(event) => {
          if (!open) return;
          if (event.key === "ArrowDown" || event.key === "ArrowUp") {
            event.preventDefault();
            setActive((selected + (event.key === "ArrowDown" ? 1 : options.length - 1)) % options.length);
          } else if (event.key === "Enter" || event.key === "Tab") {
            event.preventDefault();
            pick(selected);
          } else if (event.key === "Escape") {
            event.preventDefault();
            onDraft(draft.slice(0, mention?.start ?? draft.length));
          }
        }}
      />
    </div>
  );
}
