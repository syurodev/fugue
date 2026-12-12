import { MessageSquarePlus } from "lucide-react";
import { useCallback } from "react";
import { Banner, SlotContainer } from "../../../kit";
import { classifyHostError, NO_CAPABILITY_VM, useTranscript, useVendorProbes, useVendorSessions } from "../../data";
import { type SlotProps, useSlotActions, useSlotChrome } from "../../slot";
import { DraftComposer } from "./composer/DraftComposer";
import { SessionComposer } from "./composer/SessionComposer";
import { ResumeSessionButton } from "./ResumeSessionButton";
import { StoppedSessionBanner } from "./StoppedSessionBanner";
import { isStopped, stopNeedsBanner } from "./stoppedSession";
import { SessionTaskButton } from "./tasks/SessionTaskButton";
import { TranscriptView } from "./transcript/TranscriptView";
import { lastVendorExitCode, vendorName } from "./transcript/vendorExitModel";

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
        footer={<DraftComposer key={pane.draftNonce} lockedWorkspaceId={pane.workspaceId} seed={pane.draft} onStarted={onStarted} />}
      />
    );
  }
  return <LiveSession sessionId={sessionId} openInbox={openInbox} />;
}

function LiveSession({ sessionId, openInbox }: { readonly sessionId: string; readonly openInbox: () => void }) {
  const chrome = useSlotChrome();
  const transcript = useTranscript(sessionId);
  const { data: sessions = [] } = useVendorSessions();
  const { data: probes = [] } = useVendorProbes();
  const session = sessions.find((s) => s.sessionId === sessionId);
  const capability = probes.find((p) => p.vendor === session?.vendor)?.capability ?? NO_CAPABILITY_VM;
  const actions = useSlotActions();
  const stopped = session !== undefined && isStopped(session.state);
  const { error } = transcript;

  // A new session in the same workspace with the same vendor, model, effort and root.
  const newSessionLike = () => {
    if (!session) return;
    actions.openInThisSlot({
      kind: "session",
      title: "New session",
      workspaceId: session.workspaceId,
      draft: { vendor: session.vendor ?? "", model: session.model, effort: session.effort, rootName: session.rootName },
    });
  };

  const exitCode = lastVendorExitCode(transcript.items);
  const showStopped = stopped && stopNeedsBanner({ ...session, exitCode });
  const banner =
    showStopped || transcript.contentLocked ? (
      <div className="flex flex-col gap-xs">
        {showStopped ? (
          <StoppedSessionBanner session={session} exitCode={exitCode} vendorLabel={vendorName(session.vendor ?? "")} onNewSession={newSessionLike} />
        ) : null}
        {transcript.contentLocked ? (
          <Banner kind="warning" message="The vault is locked, so message content is hidden. Unlock it to read this session." />
        ) : null}
      </div>
    ) : undefined;

  return (
    <SlotContainer
      chrome={chrome}
      headerExtras={
        <>
          {stopped && session.resumable ? <ResumeSessionButton sessionId={sessionId} /> : null}
          <SessionTaskButton sessionId={sessionId} workspaceId={session?.workspaceId ?? ""} />
        </>
      }
      layout="centered"
      scroll="virtual"
      loading={transcript.isLoading}
      error={error && transcript.items.length === 0 ? classifyHostError(error).message : null}
      onRetry={transcript.reload}
      banner={banner}
      footerPlacement="overlay"
      footer={<SessionComposer sessionId={sessionId} />}
    >
      <TranscriptView
        sessionId={sessionId}
        vendor={session?.vendor ?? ""}
        workspaceId={session?.workspaceId ?? ""}
        rootName={session?.rootName ?? ""}
        transcript={transcript}
        openInbox={openInbox}
        activity={session?.activity ?? ""}
        thinkingTokens={session?.activityThinkingTokens ?? 0}
        subagentParentItemId={session?.subagentParentItemId ?? ""}
        subagentEvents={session?.subagentEvents ?? 0}
        backgroundTaskControl={capability.backgroundTaskControl && !stopped}
      />
    </SlotContainer>
  );
}
