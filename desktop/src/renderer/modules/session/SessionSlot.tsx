import { MessageSquarePlus } from "lucide-react";
import { useCallback } from "react";
import { Banner, SlotContainer } from "../../../kit";
import { useTranscript } from "../../data";
import { type SlotProps, useSlotActions, useSlotChrome } from "../../slot";
import { DraftComposer } from "./composer/DraftComposer";
import { SessionComposer } from "./composer/SessionComposer";
import { TranscriptView } from "./transcript/TranscriptView";

/** A pane without a session id is a draft: an empty transcript and a composer that starts the session on the first send. */
export function SessionSlot({ pane }: SlotProps) {
  const chrome = useSlotChrome();
  const actions = useSlotActions();
  const { sessionId } = pane;

  const openInbox = useCallback(() => actions.openInNewSlot({ kind: "inbox", title: "Approvals Inbox" }), [actions]);
  const onStarted = useCallback(
    (id: string) => actions.openInThisSlot({ kind: "session", title: pane.title, subtitle: pane.subtitle, sessionId: id, workspaceId: pane.workspaceId }),
    [actions, pane.title, pane.subtitle, pane.workspaceId],
  );

  if (sessionId === undefined) {
    return (
      <SlotContainer
        chrome={chrome}
        layout="centered"
        scroll="virtual"
        empty
        emptyProps={{
          icon: <MessageSquarePlus className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
          title: "New session",
          description: "Choose a model and a workspace below, then write the first message.",
          testId: "draft-empty-state",
        }}
        footerPlacement="overlay"
        footer={<DraftComposer lockedWorkspaceId={pane.workspaceId} onStarted={onStarted} />}
      />
    );
  }
  return <LiveSession sessionId={sessionId} openInbox={openInbox} />;
}

function LiveSession({ sessionId, openInbox }: { readonly sessionId: string; readonly openInbox: () => void }) {
  const chrome = useSlotChrome();
  const transcript = useTranscript(sessionId);
  const { error } = transcript;
  return (
    <SlotContainer
      chrome={chrome}
      layout="centered"
      scroll="virtual"
      loading={transcript.isLoading}
      error={error && transcript.items.length === 0 ? error.message : null}
      onRetry={transcript.reload}
      banner={
        transcript.contentLocked ? (
          <Banner kind="warning" message="The vault is locked, so message content is hidden. Unlock it to read this session." />
        ) : undefined
      }
      footerPlacement="overlay"
      footer={<SessionComposer sessionId={sessionId} />}
    >
      <TranscriptView sessionId={sessionId} transcript={transcript} openInbox={openInbox} />
    </SlotContainer>
  );
}
