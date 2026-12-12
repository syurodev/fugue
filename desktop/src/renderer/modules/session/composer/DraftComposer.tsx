import { useMemo, useState } from "react";
import { PromptComposer } from "../../../../kit";
import {
  type DraftSendError,
  effortIdsForModel,
  effortIdsOf,
  NO_CAPABILITY_VM,
  useDraftSend,
  useSeenCommands,
  useVendorModels,
  useVendorProbes,
  useVendorSessions,
  useWorkspace,
  useWorkspaces,
  VENDOR_IDS,
  type VendorId,
} from "../../../data";
import type { DraftSeed } from "../../../slot";
import { QuotaHeavyChip } from "../QuotaHeavyChip";
import { slashToken } from "./commandMenuModel";
import {
  type DraftChoice,
  defaultChoice,
  draftSendGuard,
  effortResetNote,
  modelLacksEffort,
  permissionChip,
  permissionOptions,
  recentModels,
  seedOverrides,
  type VendorMenuInput,
} from "./draftModel";
import { failureText } from "./failureText";
import { PermissionChip, WorkspaceChip } from "./MenuChips";
import { ModelChip } from "./ModelChip";
import { mentionToken } from "./mentionMenuModel";
import { useComposerAttachments } from "./useComposerAttachments";
import { useMentionMenu } from "./useMentionMenu";
import { usePromptCaret } from "./usePromptCaret";
import { usePromptLibrary } from "./usePromptLibrary";
import { useSlashMenu } from "./useSlashMenu";

export interface DraftComposerProps {
  /** Opened from a workspace in the sidebar: the workspace is locked. */
  readonly lockedWorkspaceId?: string;
  /** Opened from a stopped session: its vendor, model, effort and root. */
  readonly seed?: DraftSeed;
  /** The first send went through: the draft becomes the slot of this session. */
  readonly onStarted: (sessionId: string) => void;
}

/**
 * The composer of a draft session. Opening it makes no RPC beyond the reads the chips need; the
 * first send calls StartSession and then Send, and a refusal leaves the text and the chips as they
 * were.
 */
export function DraftComposer({ lockedWorkspaceId, seed, onStarted }: DraftComposerProps) {
  const workspaces = useWorkspaces();
  const sessions = useVendorSessions();
  const probes = useVendorProbes();
  const [overrides, setOverrides] = useState<Partial<DraftChoice>>(() => seedOverrides(seed));
  const [menuOpen, setMenuOpen] = useState(false);
  // Why the effort went back to Auto after a model change; the next pick or effort choice clears it.
  const [effortNote, setEffortNote] = useState("");
  // A seeded prompt (a work item's key) lands in the input once; editing clears it for good.
  const [text, setText] = useState(() => seed?.prompt ?? "");
  const send = useDraftSend();

  const workspaceId = overrides.workspaceId ?? lockedWorkspaceId ?? workspaces.data?.[0]?.id ?? "";
  const workspace = useWorkspace(workspaceId);
  const base = useMemo(() => defaultChoice(workspaceId, workspace.data, sessions.data ?? []), [workspaceId, workspace.data, sessions.data]);
  const choice: DraftChoice = { ...base, ...overrides, workspaceId };
  const guard = draftSendGuard(workspace.data, choice.rootName);

  const claude = useVendorModels("claude", "", menuOpen);
  const codex = useVendorModels("codex", "", menuOpen);
  const agy = useVendorModels("agy", "", menuOpen);
  const modelsOf: Record<VendorId, typeof claude> = { claude, codex, agy };
  const inputs: VendorMenuInput[] = VENDOR_IDS.map((vendor) => ({
    vendor,
    probe: probes.data?.find((p) => p.vendor === vendor),
    models: modelsOf[vendor].data,
    loading: modelsOf[vendor].isLoading,
  }));
  const capability = probes.data?.find((p) => p.vendor === choice.vendor)?.capability ?? NO_CAPABILITY_VM;
  const mode = permissionChip(capability, choice.permissionMode, "", false);
  const baseEffortIds = effortIdsOf(capability);
  const effortIds = effortIdsForModel(baseEffortIds, modelsOf[choice.vendor].data, choice.model);

  // Draft panes make no ListCommands call: they use the last list a session of the same vendor, workspace and root read.
  const seen = useSeenCommands(choice.vendor, workspaceId, choice.rootName);
  const promptCaret = usePromptCaret();
  const token = slashToken(text, promptCaret.caret);
  const slash = useSlashMenu({ text, token, placeCaret: promptCaret.place, setText, commands: seen, draft: true });
  const mToken = mentionToken(text, promptCaret.caret);
  const mention = useMentionMenu({
    text,
    token: mToken,
    placeCaret: promptCaret.place,
    setText,
    workspaceId,
    rootName: choice.rootName,
  });
  const library = usePromptLibrary({
    prompts: [],
    currentText: text,
    onPick: (picked) => {
      setText(picked);
      promptCaret.place(picked.length);
    },
    onCloseFocus: () => promptCaret.place(text.length),
  });
  const att = useComposerAttachments({ capability });

  const patch = (change: Partial<DraftChoice>) => setOverrides((prev) => ({ ...prev, ...change }));

  const submit = (value: string) => {
    void send
      .send({
        vendor: choice.vendor,
        workspaceId,
        rootName: choice.rootName,
        model: choice.model,
        effort: choice.effort,
        permissionMode: choice.permissionMode,
        text: value,
        attachments: att.toPayload(),
      })
      .then(
        (sessionId) => {
          att.clearAttachments();
          onStarted(sessionId);
        },
        () => undefined,
      );
  };

  const failure: DraftSendError | null = send.error;
  return (
    <PromptComposer
      value={text}
      onValueChange={setText}
      onSubmit={submit}
      autoFocus
      sending={send.isSending}
      sendDisabled={workspaceId === "" || guard.blocked}
      attachments={att.chipItems}
      onFilesAdded={att.addFiles}
      canAttachTextFiles={capability.fileInput}
      onRemoveAttachment={att.removeAttachment}
      accept={att.accept}
      error={guard.hint ?? att.error ?? (failure ? failureText(failure) : undefined)}
      notice={effortNote}
      placeholder="Message Fugue, / for commands"
      statusSlot={<QuotaHeavyChip vendor={choice.vendor} text={text} className="mx-md" />}
      menuSlot={library.open ? library.panel : (slash.menuSlot ?? mention.menuSlot)}
      textAria={library.open ? {} : slash.open ? slash.textAria : mention.textAria}
      onTextKeyDown={(event) => {
        library.onTextKeyDown(event);
        if (event.defaultPrevented) return;
        slash.onTextKeyDown(event);
        if (event.defaultPrevented) return;
        mention.onTextKeyDown(event);
      }}
      onComposingChange={(composing) => {
        slash.onComposingChange(composing);
        mention.onComposingChange(composing);
      }}
      onCaretChange={promptCaret.onCaretChange}
      textareaRef={promptCaret.textareaRef}
      chipsSlot={
        <>
          <ModelChip
            choice={choice}
            hasEffort={capability.effort}
            effortIds={effortIds}
            inputs={inputs}
            recent={recentModels(sessions.data ?? [], choice.vendor, workspaceId)}
            onOpenChange={setMenuOpen}
            onPick={(vendor, model) => {
              const kept = vendor === choice.vendor;
              const reset = kept && modelLacksEffort(choice.effort, effortIdsForModel(baseEffortIds, modelsOf[vendor].data, model));
              setEffortNote(reset ? effortResetNote(choice.effort, model) : "");
              patch({
                vendor,
                model,
                effort: kept && !reset ? choice.effort : "",
                permissionMode: kept ? choice.permissionMode : "",
              });
            }}
            onEffort={(effort) => {
              setEffortNote("");
              patch({ effort });
            }}
          />
          <PermissionChip
            state={mode}
            options={permissionOptions(capability, [])}
            selected={choice.permissionMode}
            onSelect={(permissionMode) => patch({ permissionMode })}
          />
          <WorkspaceChip
            workspaces={workspaces.data ?? []}
            workspace={workspace.data}
            rootName={choice.rootName}
            workspaceLocked={lockedWorkspaceId !== undefined}
            readOnly={false}
            onWorkspace={(id) => setOverrides({ workspaceId: id })}
            onRoot={(rootName) => patch({ rootName })}
          />
        </>
      }
    />
  );
}
