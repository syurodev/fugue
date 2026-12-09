import { useMemo, useState } from "react";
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
  useSubmitSessionMcpOAuthCallback,
  useToggleSessionMcp,
  useTranscript,
  useVendorModels,
  useVendorProbes,
  useVendorSessions,
  useWorkspace,
  useWorkspaces,
} from "../../../data";
import { isStopped, lockedComposerText } from "../stoppedSession";
import { isCompactedNotice } from "../transcript/compactedModel";
import { backgroundAgents } from "../transcript/subagentModel";
import { useDraftText, useViewStore } from "../viewStore";
import { BackgroundAgentsIndicator } from "./BackgroundAgentsIndicator";
import { ContextUsagePill } from "./ContextUsagePill";
import { slashToken } from "./commandMenuModel";
import { permissionChip, permissionOptions, recentModels, type VendorMenuInput } from "./draftModel";
import { McpStatusChip } from "./McpStatusChip";
import { PermissionChip, WorkspaceChip } from "./MenuChips";
import { ModelChip } from "./ModelChip";
import { NO_HISTORY, stepHistory } from "./promptHistory";
import { useComposerAttachments } from "./useComposerAttachments";
import { usePromptCaret } from "./usePromptCaret";
import { useSlashMenu } from "./useSlashMenu";

const STREAMING_STATES: ReadonlySet<string> = new Set(["running", "awaiting_approval"]);

/** The composer of a session that exists: chips read only, a Stop button while a turn runs, ↑/↓ over earlier prompts. */
export function SessionComposer({ sessionId }: { readonly sessionId: string }) {
  const transcript = useTranscript(sessionId);
  const sessions = useVendorSessions();
  const probes = useVendorProbes();
  const workspaces = useWorkspaces();
  const session = sessions.data?.find((s) => s.sessionId === sessionId);
  const workspace = useWorkspace(session?.workspaceId ?? "");
  const send = useSendPrompt(sessionId);
  const interrupt = useInterruptSession(sessionId);
  const setMode = useSetSessionMode(sessionId);
  const setModel = useSetSessionModel(sessionId);
  const [modelMenuOpen, setModelMenuOpen] = useState(false);
  const [text, setText] = useDraftText(sessionId);
  const [history, setHistory] = useState(NO_HISTORY);
  const prompts = useMemo(() => transcript.items.filter((i) => i.kind === "user_message").map((i) => i.view.text), [transcript.items]);

  const agents = useMemo(() => backgroundAgents(transcript.items), [transcript.items]);
  const requestJump = useViewStore((s) => s.requestJump);
  const agentCount = Math.max(agents.length, session?.backgroundAgents ?? 0);

  const state = session?.state ?? transcript.sessionState;
  const closed = isStopped(state);
  const vendor = session?.vendor ?? "claude";
  const probe = probes.data?.find((p) => p.vendor === vendor);
  const capability = probe?.capability ?? NO_CAPABILITY_VM;
  const canSwitchModel = capability.liveModelSwitch && !closed;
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
    closed ? "" : sessionId,
    { vendor: session?.vendor, workspaceId: session?.workspaceId ?? "", rootName: session?.rootName ?? "" },
    token !== undefined,
  );
  const slash = useSlashMenu({ text, token, placeCaret: promptCaret.place, setText, commands, draft: false, disabled: closed });
  const att = useComposerAttachments({ storageKey: sessionId, capability });
  const error = att.error ?? send.error?.message ?? setMode.error?.message ?? setModel.error?.message ?? interrupt.error?.message;

  const submit = (value: string) => {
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

  return (
    <PromptComposer
      value={text}
      onValueChange={setText}
      onSubmit={submit}
      onStop={() => interrupt.mutate()}
      attachments={att.chipItems}
      onFilesAdded={att.addFiles}
      onRemoveAttachment={att.removeAttachment}
      accept={att.accept}
      streaming={STREAMING_STATES.has(state)}
      sending={send.isPending}
      disabled={closed}
      error={closed ? lockedComposerText(session?.resumable ?? false, session?.resumeBlock ?? "") : error}
      placeholder="Message Fugue, / for commands"
      statusSlot={
        <BackgroundAgentsIndicator
          count={agentCount}
          onShow={() => {
            const first = agents[0];
            if (first) requestJump(sessionId, first.id);
          }}
        />
      }
      menuSlot={slash.menuSlot}
      textAria={slash.textAria}
      onComposingChange={slash.onComposingChange}
      onCaretChange={promptCaret.onCaretChange}
      textareaRef={promptCaret.textareaRef}
      onTextKeyDown={(event) => {
        slash.onTextKeyDown(event);
        if (event.defaultPrevented) return;
        if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
        const step = stepHistory(prompts, history, event.key, event.currentTarget.value, event.nativeEvent.isComposing);
        if (step.text === undefined) return;
        event.preventDefault();
        setHistory(step.state);
        setText(step.text);
      }}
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
          {capability.liveMcpControl ? (
            <McpStatusChip
              sessionId={sessionId}
              servers={mcpStatus.data ?? []}
              isLoading={mcpStatus.isLoading}
              disabled={closed}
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
          ) : null}
          <WorkspaceChip
            readOnly
            workspaces={workspaces.data ?? []}
            workspace={workspace.data}
            rootName={session?.rootName ?? ""}
            workspaceLocked
            onWorkspace={() => undefined}
            onRoot={() => undefined}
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
