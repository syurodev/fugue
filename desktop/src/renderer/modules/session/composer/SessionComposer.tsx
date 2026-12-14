import { useEffect, useMemo, useRef, useState } from "react";
import { PromptComposer } from "../../../../kit";
import {
  NO_CAPABILITY_VM,
  useAuthenticateSessionMcp,
  useContextUsage,
  useContextUsageAutoRefresh,
  useInterruptSession,
  useReconnectSessionMcp,
  useSendPrompt,
  useSessionCommands,
  useSessionMcpStatus,
  useSetSessionMode,
  useSetSessionModel,
  useSteerSession,
  useSubmitSessionMcpOAuthCallback,
  useToggleSessionMcp,
  useTranscript,
  useVendorModels,
  useVendorProbes,
  useVendorSessions,
} from "../../../data";
import { useSlotActions } from "../../../slot";
import { QuotaHeavyChip } from "../QuotaHeavyChip";
import { isStopped, lockedComposerText, QUIET_STOP_HINT, RESUMING_HINT, sendResumes } from "../stoppedSession";
import { isCompactedNotice } from "../transcript/compactedModel";
import { extractSubagentRuns, summarizeSubagents } from "../transcript/subagentSlotModel";
import { useDraftText, useQueuedPrompts, useViewStore } from "../viewStore";
import { revokeAttachmentPreviews, toPromptAttachments } from "./attachmentModel";
import { ContextUsagePill } from "./ContextUsagePill";
import { slashToken } from "./commandMenuModel";
import { permissionChip, permissionOptions, recentModels, type VendorMenuInput } from "./draftModel";
import { McpStatusChip } from "./McpStatusChip";
import { PermissionChip } from "./MenuChips";
import { ModelChip } from "./ModelChip";
import { mentionToken } from "./mentionMenuModel";
import { NO_HISTORY, stepHistory } from "./promptHistory";
import { QueuedPromptsBar } from "./QueuedPromptsBar";
import { SubagentsHeaderButton } from "./SubagentsHeaderButton";
import { canEnqueue, enqueuePrompt, type QueuedPrompt, removeQueuedPrompt, streamingSubmitMode } from "./steerQueueModel";
import { useComposerAttachments } from "./useComposerAttachments";
import { useMentionMenu } from "./useMentionMenu";
import { usePromptCaret } from "./usePromptCaret";
import { usePromptLibrary } from "./usePromptLibrary";
import { useSlashMenu } from "./useSlashMenu";

const STREAMING_STATES: ReadonlySet<string> = new Set(["running", "awaiting_approval"]);

/** The composer of a session that exists: chips read only, a Stop button while a turn runs, ↑/↓ over earlier prompts. */
export function SessionComposer({ sessionId }: { readonly sessionId: string }) {
  const transcript = useTranscript(sessionId);
  const sessions = useVendorSessions();
  const probes = useVendorProbes();
  const session = sessions.data?.find((s) => s.sessionId === sessionId);
  const send = useSendPrompt(sessionId);
  const steer = useSteerSession(sessionId);
  const interrupt = useInterruptSession(sessionId);
  const setMode = useSetSessionMode(sessionId);
  const setModel = useSetSessionModel(sessionId);
  const [modelMenuOpen, setModelMenuOpen] = useState(false);
  const [text, setText] = useDraftText(sessionId);
  const [history, setHistory] = useState(NO_HISTORY);
  const prompts = useMemo(() => transcript.items.filter((i) => i.kind === "user_message").map((i) => i.view.text), [transcript.items]);

  const slotActions = useSlotActions();
  const subagentRuns = useMemo(() => extractSubagentRuns(transcript.items), [transcript.items]);
  const subagentSummary = useMemo(() => summarizeSubagents(subagentRuns, session?.backgroundAgents ?? 0), [subagentRuns, session?.backgroundAgents]);

  const state = session?.state ?? transcript.sessionState;
  const stopped = isStopped(state);
  // Send resumes a resumable stopped session, so only a blocked one locks the composer (FUG-214).
  const closed = stopped && !(session !== undefined && sendResumes(session));
  const quietHint = stopped && !closed ? (send.isPending ? RESUMING_HINT : QUIET_STOP_HINT) : undefined;
  const vendor = session?.vendor ?? "claude";
  const probe = probes.data?.find((p) => p.vendor === vendor);
  const capability = probe?.capability ?? NO_CAPABILITY_VM;
  const canSwitchModel = capability.liveModelSwitch && !stopped;
  const vendorModels = useVendorModels(vendor, "", canSwitchModel && modelMenuOpen);
  const modelInputs: VendorMenuInput[] = canSwitchModel ? [{ vendor, probe, models: vendorModels.data, loading: vendorModels.isLoading }] : [];
  const contextUsage = useContextUsage(sessionId, capability.contextUsage);
  const compactions = useMemo(() => transcript.items.filter(isCompactedNotice).length, [transcript.items]);
  useContextUsageAutoRefresh(sessionId, capability.contextUsage, { state, model: session?.model ?? "", compactions });
  const mcpStatus = useSessionMcpStatus(sessionId, capability.liveMcpControl);
  const reconnectMcp = useReconnectSessionMcp(sessionId);
  const toggleMcp = useToggleSessionMcp(sessionId);
  const authenticateMcp = useAuthenticateSessionMcp(sessionId);
  const submitMcpCallback = useSubmitSessionMcpOAuthCallback(sessionId);
  const mode = permissionChip(capability, session?.permissionMode ?? "", session?.pendingPermissionMode ?? "", true);
  // A stopped session has no actor to ask; the host is asked only once the caret is in a slash word (the first `/`).
  const promptCaret = usePromptCaret();
  const token = slashToken(text, promptCaret.caret);
  const commands = useSessionCommands(
    stopped ? "" : sessionId,
    { vendor: session?.vendor, workspaceId: session?.workspaceId ?? "", rootName: session?.rootName ?? "" },
    token !== undefined,
  );
  const slash = useSlashMenu({ text, token, placeCaret: promptCaret.place, setText, commands, draft: false, disabled: stopped });
  const mToken = mentionToken(text, promptCaret.caret);
  const mention = useMentionMenu({
    text,
    token: mToken,
    placeCaret: promptCaret.place,
    setText,
    workspaceId: session?.workspaceId ?? "",
    rootName: session?.rootName ?? "",
    disabled: closed,
  });
  const library = usePromptLibrary({
    prompts,
    currentText: text,
    disabled: closed,
    onPick: (picked) => {
      setText(picked);
      promptCaret.place(picked.length);
    },
    onCloseFocus: () => promptCaret.place(text.length),
  });
  const att = useComposerAttachments({ storageKey: sessionId, capability });
  const [queued, setQueued] = useQueuedPrompts(sessionId);
  const [queueError, setQueueError] = useState<string | undefined>();
  const [failedQueueId, setFailedQueueId] = useState<string | undefined>();
  const dispatchingRef = useRef(false);

  const streaming = STREAMING_STATES.has(state);
  const submitMode = streamingSubmitMode(streaming, capability.steer);
  const error =
    att.error ?? queueError ?? steer.error?.message ?? send.error?.message ?? setMode.error?.message ?? setModel.error?.message ?? interrupt.error?.message;

  // Dispatch the oldest queued prompt once the session returns to ready.
  useEffect(() => {
    if (state !== "ready" || closed || send.isPending || dispatchingRef.current) return;
    const head = queued[0];
    if (!head || head.id === failedQueueId) return;
    dispatchingRef.current = true;
    send.mutate(
      { text: head.text, attachments: toPromptAttachments(head.attachments) },
      {
        onSuccess: () => {
          const latest = useViewStore.getState().queuedPrompts[sessionId] ?? [];
          setQueued(removeQueuedPrompt(latest, head.id));
          revokeAttachmentPreviews(head.attachments);
          setFailedQueueId(undefined);
          setQueueError(undefined);
        },
        onError: () => {
          setFailedQueueId(head.id);
        },
        onSettled: () => {
          dispatchingRef.current = false;
        },
      },
    );
  }, [state, closed, send, queued, failedQueueId, sessionId, setQueued]);

  const submit = (value: string) => {
    setQueueError(undefined);
    if (submitMode === "steer") {
      steer.mutate(
        { text: value, attachments: att.toPayload() },
        {
          onSuccess: () => {
            setText("");
            att.clearAttachments();
          },
        },
      );
      return;
    }
    if (submitMode === "queue") {
      const limitErr = canEnqueue(queued);
      if (limitErr) {
        setQueueError(limitErr);
        return;
      }
      const attachments = att.detachAttachments();
      setQueued(enqueuePrompt(queued, { id: crypto.randomUUID(), text: value, attachments }));
      setText("");
      return;
    }
    send.mutate(
      { text: value, attachments: att.toPayload() },
      {
        onSuccess: () => {
          setText("");
          att.clearAttachments();
        },
      },
    );
  };

  const handleEditQueued = (item: QueuedPrompt) => {
    setQueued(removeQueuedPrompt(queued, item.id));
    if (failedQueueId === item.id) setFailedQueueId(undefined);
    setQueueError(undefined);
    setText(item.text);
    att.replaceAttachments(item.attachments);
  };

  const handleRemoveQueued = (id: string) => {
    const target = queued.find((q) => q.id === id);
    if (target) revokeAttachmentPreviews(target.attachments);
    setQueued(removeQueuedPrompt(queued, id));
    if (failedQueueId === id) setFailedQueueId(undefined);
    setQueueError(undefined);
  };

  const handleSendQueuedNow = (item: QueuedPrompt) => {
    setQueueError(undefined);
    steer.mutate(
      { text: item.text, attachments: toPromptAttachments(item.attachments) },
      {
        onSuccess: () => {
          const latest = useViewStore.getState().queuedPrompts[sessionId] ?? [];
          setQueued(removeQueuedPrompt(latest, item.id));
          revokeAttachmentPreviews(item.attachments);
          if (failedQueueId === item.id) setFailedQueueId(undefined);
          setQueueError(undefined);
        },
      },
    );
  };

  return (
    <PromptComposer
      value={text}
      onValueChange={setText}
      onSubmit={submit}
      onStop={() => interrupt.mutate()}
      attachments={att.chipItems}
      onFilesAdded={att.addFiles}
      canAttachTextFiles={capability.fileInput}
      onRemoveAttachment={att.removeAttachment}
      accept={att.accept}
      streaming={streaming}
      canSubmitWhileStreaming={!closed}
      streamingSubmitLabel={submitMode === "steer" ? "Steer response (Enter)" : "Queue message (Enter)"}
      sending={send.isPending || steer.isPending}
      disabled={closed}
      error={closed ? lockedComposerText(session?.resumeBlock ?? "") : error}
      placeholder="Message Fugue, / for commands"
      statusSlot={
        <>
          <QuotaHeavyChip vendor={vendor} text={text} className="mx-md" />
          {quietHint ? (
            <p data-testid="stopped-composer-hint" className="px-md text-micro text-fg-muted">
              {quietHint}
            </p>
          ) : null}
          <QueuedPromptsBar
            items={queued}
            onSendNow={capability.steer && !closed ? handleSendQueuedNow : undefined}
            sendNowDisabled={steer.isPending}
            onEdit={handleEditQueued}
            onRemove={handleRemoveQueued}
          />
        </>
      }
      menuSlot={library.open ? library.panel : (slash.menuSlot ?? mention.menuSlot)}
      textAria={library.open ? {} : slash.open ? slash.textAria : mention.textAria}
      onComposingChange={(composing) => {
        slash.onComposingChange(composing);
        mention.onComposingChange(composing);
      }}
      onCaretChange={promptCaret.onCaretChange}
      textareaRef={promptCaret.textareaRef}
      onTextKeyDown={(event) => {
        library.onTextKeyDown(event);
        if (event.defaultPrevented) return;
        slash.onTextKeyDown(event);
        if (event.defaultPrevented) return;
        mention.onTextKeyDown(event);
        if (event.defaultPrevented) return;
        if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
        const step = stepHistory(prompts, history, event.key, event.currentTarget.value, event.nativeEvent.isComposing);
        if (step.text === undefined) return;
        event.preventDefault();
        setHistory(step.state);
        setText(step.text);
      }}
      headerSlot={
        subagentSummary.total > 0 || capability.liveMcpControl ? (
          <>
            {subagentSummary.total > 0 ? (
              <SubagentsHeaderButton
                summary={subagentSummary}
                runs={subagentRuns}
                onOpen={() =>
                  slotActions.openInNewSlot({
                    kind: "subagents",
                    title: "Subagents",
                    subtitle: session?.title || undefined,
                    sessionId,
                  })
                }
              />
            ) : null}
            {capability.liveMcpControl ? (
              <div className="ml-auto flex shrink-0 items-center gap-xs">
                <McpStatusChip
                  sessionId={sessionId}
                  servers={mcpStatus.data ?? []}
                  isLoading={mcpStatus.isLoading}
                  disabled={stopped}
                  error={mcpStatus.error ?? reconnectMcp.error ?? toggleMcp.error}
                  busyServer={
                    reconnectMcp.isPending
                      ? reconnectMcp.variables
                      : toggleMcp.isPending
                        ? toggleMcp.variables?.name
                        : authenticateMcp.isPending
                          ? authenticateMcp.variables
                          : undefined
                  }
                  onRefresh={mcpStatus.refetch}
                  onToggle={(name, enabled) => toggleMcp.mutate({ name, enabled })}
                  onReconnect={(name) => reconnectMcp.mutate(name)}
                  onAuthenticate={(name) => authenticateMcp.mutateAsync(name)}
                  onSubmitOAuthCallback={(name, callbackUrl) => submitMcpCallback.mutateAsync({ name, callbackUrl })}
                />
              </div>
            ) : null}
          </>
        ) : undefined
      }
      chipsSlot={
        <>
          <ModelChip
            readOnly={!canSwitchModel}
            effortReadOnly
            choice={{
              vendor,
              model: session?.model ?? "",
              effort: session?.effort ?? "",
              permissionMode: "",
              workspaceId: session?.workspaceId ?? "",
              rootName: session?.rootName ?? "",
            }}
            hasEffort={capability.effort}
            inputs={modelInputs}
            recent={canSwitchModel ? recentModels(sessions.data ?? [], vendor, session?.workspaceId ?? "") : []}
            onOpenChange={setModelMenuOpen}
            onPick={(_v, model) => setModel.mutate(model)}
            onEffort={() => undefined}
          />
          <PermissionChip
            state={mode}
            options={permissionOptions(capability, session?.availablePermissionModes ?? [])}
            selected={session?.permissionMode ?? ""}
            onSelect={(next) => setMode.mutate(next)}
          />
        </>
      }
      trailingSlot={
        capability.contextUsage ? (
          <ContextUsagePill usage={contextUsage.data} isLoading={contextUsage.isLoading} error={contextUsage.error} onRefresh={contextUsage.refetch} />
        ) : undefined
      }
    />
  );
}
