import { useEffect, useMemo, useRef, useState } from "react";
import { type AnchorRequest, VirtualList } from "../../../../kit";
import { type UseTranscriptResult, usePendingInteractions } from "../../../data";
import { useViewStore } from "../viewStore";
import { FileRefsProvider } from "./FileRefsProvider";
import { placeLiveTurn, thinkingTokensLabel } from "./liveTurn";
import { RowEnterContext } from "./RowEnter";
import { createRowEnterController } from "./rowEnterModel";
import { SessionContext } from "./SessionContext";
import { type RenderRow, TranscriptRowView } from "./TranscriptRowView";
import { turnFooters } from "./turnMetaModel";
import { buildRows, lastTurnAnchorKey } from "./turnModel";

const ESTIMATED_ROW_PX = 72;
/** Anchor nonces of a jump request start here, apart from the counter of the new-message anchors. */
const JUMP_NONCE_BASE = 1_000_000;

export interface TranscriptViewProps {
  readonly sessionId: string;
  /** The session's vendor, so a vendor exit names it. */
  readonly vendor?: string;
  /** The session's workspace and root, so a local image in a message is read against them. */
  readonly workspaceId?: string;
  readonly rootName?: string;
  readonly transcript: UseTranscriptResult;
  readonly openInbox: () => void;
  /** The live state of the running turn (`queued`, `requesting`, ...) and its thinking tokens; empty and 0 when none. */
  readonly activity?: string;
  readonly thinkingTokens?: number;
  /** Live nested-work tally for a running Task tool call. */
  readonly subagentParentItemId?: string;
  readonly subagentEvents?: number;
  /** True when the session supports stopping/backgrounding running tasks and cancelling queued prompts. */
  readonly backgroundTaskControl?: boolean;
}

/**
 * One session's transcript in a virtual list that follows the bottom while the user is there.
 * Reopening a session starts at the last turn's user message; sending anchors the new message
 * near the top; loading older history keeps the row being read in place.
 */
export function TranscriptView({
  sessionId,
  vendor = "",
  workspaceId = "",
  rootName = "",
  transcript,
  openInbox,
  activity = "",
  thinkingTokens = 0,
  subagentParentItemId = "",
  subagentEvents = 0,
  backgroundTaskControl = false,
}: TranscriptViewProps) {
  const pending = usePendingInteractions({ sessionId });
  const { items, hasOlder, loadOlder, liveIds } = transcript;

  // Which rows enter (desktop-app §5.4): the ids present when the first page arrived are history, and only
  // ids the data layer reports as arrived by a live event after that animate. Pages, snapshots and a
  // reopened slot (a new view starts from its own baseline) never do. Idempotent, so a render may repeat.
  const [enter] = useState(() => createRowEnterController());
  if (!transcript.isLoading) {
    enter.baseline(items.map((i) => i.id));
    enter.observe(liveIds, performance.now());
  }

  const lastItem = items[items.length - 1];
  const streaming = lastItem?.streaming !== undefined;
  // A subagent detached from the turn keeps its own "running" status after the turn ended; it is not the turn.
  const running = streaming || (lastItem?.metadata.status === "running" && !lastItem.metadata.background) || transcript.sessionState === "running";
  const live = useMemo(() => {
    const stored = buildRows(items, turnFooters(items, running));
    return { stored, placement: placeLiveTurn(stored, running, activity, thinkingTokens) };
  }, [items, running, activity, thinkingTokens]);

  const rows = useMemo<RenderRow[]>(() => {
    const out: RenderRow[] = [...live.stored];
    const line = live.placement.statusLine;
    if (line) {
      out.push({
        type: "live-turn",
        key: "live-turn",
        label: line.label,
        tokens: line.tokens,
        cancellable: backgroundTaskControl && activity.trim().toLowerCase() === "queued",
      });
    }
    for (const request of pending.items) out.push({ type: "pending-request", key: `req:${request.requestId}`, request });
    return out;
  }, [live, pending.items, backgroundTaskControl, activity]);

  const [anchor, setAnchor] = useState<AnchorRequest | undefined>(undefined);
  const newestUserSeq = useRef<number | null>(null);
  const opened = useRef(false);
  useEffect(() => {
    if (transcript.isLoading) return;
    const last = items.findLast((i) => i.kind === "user_message");
    if (!opened.current) {
      opened.current = true;
      newestUserSeq.current = last?.sequence ?? 0;
      const key = lastTurnAnchorKey(items);
      if (key) setAnchor({ key, nonce: 1 });
      return;
    }
    if (last && last.sequence > (newestUserSeq.current ?? 0)) {
      newestUserSeq.current = last.sequence;
      setAnchor((prev) => ({ key: last.id, nonce: (prev?.nonce ?? 0) + 1 }));
    }
  }, [items, transcript.isLoading]);

  // A control outside the list (the background agents indicator) asks for an item: its row is the anchor.
  const jump = useViewStore((s) => s.jumps[sessionId]);
  const consumeJump = useViewStore((s) => s.consumeJump);
  const setOpen = useViewStore((s) => s.setOpen);
  useEffect(() => {
    // Only a new request moves the list; consuming it after opening its group prevents re-jumping on remount.
    if (!jump) return;
    const target = live.stored.find((row) => row.type === "work" && row.items.some((i) => i.id === jump.itemId));
    if (!target) return;
    setOpen(target.key, true);
    consumeJump(sessionId, jump.nonce);
    setAnchor({ key: target.key, nonce: JUMP_NONCE_BASE + jump.nonce });
  }, [jump, live.stored, sessionId, consumeJump, setOpen]);

  const tokensRowKey = live.placement.tokensRowKey;
  const tokensLabel = thinkingTokensLabel(thinkingTokens);
  const subagentActivity = useMemo(
    () => (subagentParentItemId !== "" && subagentEvents > 0 ? { parentItemId: subagentParentItemId, events: subagentEvents } : null),
    [subagentParentItemId, subagentEvents],
  );
  const context = useMemo(
    () => ({
      sessionId,
      vendor,
      workspaceId,
      rootName,
      openInbox,
      liveTokens: tokensRowKey ? { rowKey: tokensRowKey, label: tokensLabel } : null,
      subagentActivity,
      backgroundTaskControl,
    }),
    [sessionId, vendor, workspaceId, rootName, openInbox, tokensRowKey, tokensLabel, subagentActivity, backgroundTaskControl],
  );

  return (
    <SessionContext value={context}>
      <FileRefsProvider sessionId={sessionId} workspaceId={context.workspaceId} rootName={context.rootName}>
        <RowEnterContext value={enter}>
          <VirtualList
            ariaLabel="Session transcript"
            role="log"
            busy={streaming}
            items={rows}
            getItemKey={(row) => row.key}
            estimateSize={() => ESTIMATED_ROW_PX}
            layout="centered"
            followBottom
            gapClassName="pb-xl"
            latestBusy={running}
            anchorRequest={anchor}
            onReachStart={hasOlder ? loadOlder : undefined}
            renderItem={(row) => <TranscriptRowView row={row} />}
          />
        </RowEnterContext>
      </FileRefsProvider>
    </SessionContext>
  );
}
