import { useEffect, useMemo, useRef, useState } from "react";
import { type AnchorRequest, VirtualList } from "../../../../kit";
import { type UseTranscriptResult, usePendingInteractions } from "../../../data";
import { SessionContext } from "./SessionContext";
import { type RenderRow, TranscriptRowView } from "./TranscriptRowView";
import { buildRows, lastTurnAnchorKey } from "./turnModel";

const ESTIMATED_ROW_PX = 72;

export interface TranscriptViewProps {
  readonly sessionId: string;
  readonly transcript: UseTranscriptResult;
  readonly openInbox: () => void;
}

/**
 * One session's transcript in a virtual list that follows the bottom while the user is there.
 * Reopening a session starts at the last turn's user message; sending anchors the new message
 * near the top; loading older history keeps the row being read in place.
 */
export function TranscriptView({ sessionId, transcript, openInbox }: TranscriptViewProps) {
  const pending = usePendingInteractions({ sessionId });
  const { items, hasOlder, loadOlder } = transcript;

  const rows = useMemo<RenderRow[]>(() => {
    const out: RenderRow[] = buildRows(items);
    for (const request of pending.items) out.push({ type: "pending-request", key: `req:${request.requestId}`, request });
    return out;
  }, [items, pending.items]);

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

  const lastItem = items[items.length - 1];
  const streaming = lastItem?.streaming !== undefined;
  const running = streaming || lastItem?.metadata.status === "running" || transcript.sessionState === "running";
  const context = useMemo(() => ({ sessionId, openInbox }), [sessionId, openInbox]);

  return (
    <SessionContext value={context}>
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
    </SessionContext>
  );
}
