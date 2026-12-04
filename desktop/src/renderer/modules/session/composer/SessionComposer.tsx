import { useMemo, useState } from "react";
import { PromptComposer } from "../../../../kit";
import {
  NO_CAPABILITY_VM,
  useInterruptSession,
  useSendPrompt,
  useSessionCommands,
  useSetSessionMode,
  useTranscript,
  useVendorProbes,
  useVendorSessions,
  useWorkspace,
  useWorkspaces,
} from "../../../data";
import { isStopped, lockedComposerText } from "../stoppedSession";
import { useDraftText } from "../viewStore";
import { slashQuery } from "./commandMenuModel";
import { permissionChip, permissionOptions } from "./draftModel";
import { PermissionChip, WorkspaceChip } from "./MenuChips";
import { ModelChip } from "./ModelChip";
import { NO_HISTORY, stepHistory } from "./promptHistory";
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
  const [text, setText] = useDraftText(sessionId);
  const [history, setHistory] = useState(NO_HISTORY);
  const prompts = useMemo(() => transcript.items.filter((i) => i.kind === "user_message").map((i) => i.view.text), [transcript.items]);

  const state = session?.state ?? transcript.sessionState;
  const closed = isStopped(state);
  const vendor = session?.vendor ?? "claude";
  const capability = probes.data?.find((p) => p.vendor === vendor)?.capability ?? NO_CAPABILITY_VM;
  const mode = permissionChip(capability, session?.permissionMode ?? "", session?.pendingPermissionMode ?? "", true);
  // A stopped session has no actor to ask; the host is asked only once the prompt is a bare command (the first `/`).
  const commands = useSessionCommands(
    closed ? "" : sessionId,
    { vendor: session?.vendor, workspaceId: session?.workspaceId ?? "", rootName: session?.rootName ?? "" },
    slashQuery(text) !== undefined,
  );
  const slash = useSlashMenu({ text, setText, commands, draft: false, disabled: closed });
  const error = send.error?.message ?? setMode.error?.message ?? interrupt.error?.message;

  const submit = (value: string) => {
    send.mutate(value, { onSuccess: () => setText("") });
  };

  return (
    <PromptComposer
      value={text}
      onValueChange={setText}
      onSubmit={submit}
      onStop={() => interrupt.mutate()}
      streaming={STREAMING_STATES.has(state)}
      sending={send.isPending}
      disabled={closed}
      error={closed ? lockedComposerText(session?.resumable ?? false, session?.resumeBlock ?? "") : error}
      placeholder="Message Fugue, / for commands"
      menuSlot={slash.menuSlot}
      textAria={slash.textAria}
      onComposingChange={slash.onComposingChange}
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
            readOnly
            choice={{
              vendor,
              model: session?.model ?? "",
              effort: session?.effort ?? "",
              permissionMode: "",
              workspaceId: session?.workspaceId ?? "",
              rootName: session?.rootName ?? "",
            }}
            hasEffort={capability.effort}
            inputs={[]}
            recent={[]}
            onOpenChange={() => undefined}
            onPick={() => undefined}
            onEffort={() => undefined}
          />
          <PermissionChip
            state={mode}
            options={permissionOptions(capability, session?.availablePermissionModes ?? [])}
            selected={session?.permissionMode ?? ""}
            onSelect={(next) => setMode.mutate(next)}
          />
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
    />
  );
}
