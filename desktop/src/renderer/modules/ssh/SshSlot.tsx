// The SSH configurations screen (FUG-287, ssh.mdx §9): a list on the left, a form on the right, like the secret store
// a screen of its own in its own slot. This file owns what is selected and the dialogs; the panes are in their own
// files. A passphrase or password is write-only and cleared after a save.

import { ChevronLeft, Copy, FileInput, Plus, Server, Trash2 } from "lucide-react";
import { type ReactNode, useEffect, useId, useMemo, useState } from "react";
import { Banner, Button, cn, Dialog, IconButton, ScrollArea, SlotContainer, Tooltip } from "../../../kit";
import { AgentBanner, AgentDiff, AgentReplaceCard, AgentSecretNote, agentChanges, applyDraft, clearsStoredSecret, stillAgentFilled } from "../../agentui";
import {
  classifySshError,
  draftFromCandidate,
  draftFromConfig,
  emptySshDraft,
  hasErrors,
  isDirty,
  parsePort,
  type SshConfigVM,
  type SshDraft,
  type SshDraftErrors,
  type SshImportCandidateVM,
  secretToSend,
  sshFailureText,
  useSshCall,
  useSshConfigs,
  useWorkspaces,
  validateSshDraft,
} from "../../data";
import { type SlotProps, useSlotChrome } from "../../slot";
import { ServerText } from "./ServerText";
import { SshDeleteDialog } from "./SshDeleteDialog";
import { SshForm } from "./SshForm";
import { SshImportDialog } from "./SshImportDialog";
import { SshList } from "./SshList";
import { SshTestPanel } from "./SshTestPanel";
import { previewSshDraft, type SshPrefillContext, sshPrefillAdapter } from "./sshPrefill";
import { type SshAgentApplication, useSshAgentRequests } from "./useSshAgentRequests";
import { useSshTest } from "./useSshTest";

type Selection = { readonly kind: "config"; readonly id: string } | { readonly kind: "new"; readonly seed: SshDraft; readonly nonce: number };

const ICON = "size-[var(--icon-sm)]";

/** The key file chooser the preload offers; undefined in a browser preview, where the path is typed. */
function pickKeyFileBridge(): (() => Promise<string | null>) | undefined {
  const bridge = typeof window === "undefined" ? undefined : window.fugue;
  return bridge?.pickKeyFile ? () => bridge.pickKeyFile?.() ?? Promise.resolve(null) : undefined;
}

/** One screen per workspace: opening another workspace's configurations in the same slot starts clean. */
export function SshSlot({ pane }: SlotProps) {
  return <SshView key={pane.workspaceId ?? ""} pane={pane} />;
}

interface EditorProps {
  readonly seed: SshDraft;
  readonly saved: SshConfigVM | undefined;
  readonly configs: readonly SshConfigVM[];
  readonly workspaceId: string;
  readonly workspaceName: string;
  readonly withheld: boolean;
  readonly onSaved: (config: SshConfigVM) => void;
  readonly onDuplicated: (config: SshConfigVM) => void;
  readonly onDeleted: () => void;
  readonly onBack: () => void;
  /** Whether the form holds changes the user has not saved: the slot asks before it leaves them behind. */
  readonly onUnsavedChange: (unsaved: boolean) => void;
  /** A draft an agent sent for this form, applied once as it mounts (FUG-303). The user still reviews and saves. */
  readonly agent?: SshAgentApplication | undefined;
  /** The question "Replace with the agent's draft?" for this form, shown above it, inside the scrolling area. */
  readonly agentAsk?: ReactNode;
}

function SshEditor({
  seed,
  saved,
  configs,
  workspaceId,
  workspaceName,
  withheld,
  onSaved,
  onDuplicated,
  onDeleted,
  onBack,
  onUnsavedChange,
  agent,
  agentAsk,
}: EditorProps) {
  const context = useMemo<SshPrefillContext>(() => ({ configs }), [configs]);
  const [initial] = useState(() => (agent ? applyDraft(sshPrefillAdapter, seed, agent.request.draft, context) : null));
  const [draft, setDraft] = useState<SshDraft>(initial?.form ?? seed);
  // The fields an agent filled and the user has not edited; each shows a marker.
  const [filled, setFilled] = useState<ReadonlySet<string>>(initial?.filled ?? new Set());
  const editDraft = (next: SshDraft) => {
    setFilled((was) => stillAgentFilled(sshPrefillAdapter, was, draft, next, context));
    setDraft(next);
  };
  const changes = saved ? agentChanges(sshPrefillAdapter, filled, draftFromConfig(saved), draft, context) : [];
  // UIA-14: an endpoint the agent changed and the user left alone drops the stored secret, unless a new one is typed now.
  const agentClearsSecret = clearsStoredSecret(changes, saved?.hasSecret ?? false, draft.secret !== "");
  const [showErrors, setShowErrors] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [nameTaken, setNameTaken] = useState<string | null>(null);
  const [deleting, setDeleting] = useState(false);
  const save = useSshCall((actions, input: Parameters<typeof actions.save>[0]) => actions.save(input));
  const duplicate = useSshCall((actions, config: SshConfigVM) => actions.duplicate(config.id, workspaceId));
  const [saveNonce, setSaveNonce] = useState(0);
  const controls = useSshTest(saved, workspaceId, saveNonce);
  const formId = useId();

  const errors: SshDraftErrors = {
    ...validateSshDraft(draft),
    ...(nameTaken !== null && nameTaken === draft.name ? { name: "Another configuration in this scope already uses that name." } : {}),
  };
  const dirty = isDirty(draft, saved);
  // A new form counts as changed once it differs from what it started with (an import fills it before the user touches it).
  const unsaved = saved ? dirty : JSON.stringify(draft) !== JSON.stringify(seed);
  useEffect(() => {
    onUnsavedChange(unsaved);
    return () => onUnsavedChange(false);
  }, [unsaved, onUnsavedChange]);
  const busy = save.isPending || duplicate.isPending;

  const submit = async () => {
    setShowErrors(true);
    setSaveError(null);
    if (hasErrors(errors) || busy || withheld) return;
    const port = parsePort(draft.port);
    if (port === null) return;
    const secret = secretToSend(draft);
    try {
      const result = await save.run({
        id: draft.id,
        name: draft.name,
        host: draft.host,
        port,
        user: draft.user,
        auth: draft.auth,
        keyPath: draft.keyPath,
        saveMode: draft.saveMode,
        proxyJumpId: draft.proxyJumpId,
        scope: draft.scope,
        workspaceId: draft.workspaceId,
        secret,
        clearSecret: draft.clearSecret || agentClearsSecret,
      });
      // The secret field is empty again, whatever was typed: the host never sends one back.
      setDraft(draftFromConfig(result));
      setFilled(new Set());
      setSaveNonce((n) => n + 1);
      setShowErrors(false);
      onSaved(result);
    } catch (error) {
      const failure = classifySshError(error);
      if (failure.kind === "name_taken") setNameTaken(draft.name);
      else setSaveError(sshFailureText(failure));
    }
  };

  const doDuplicate = async () => {
    if (!saved) return;
    setSaveError(null);
    try {
      onDuplicated(await duplicate.run(saved));
    } catch (error) {
      setSaveError(sshFailureText(classifySshError(error)));
    }
  };

  return (
    <div data-part="ssh-editor" className="flex min-h-0 min-w-0 flex-1 flex-col">
      <div className="flex flex-wrap items-center justify-between gap-sm border-b border-border-subtle px-lg py-md">
        <div className="flex min-w-0 items-center gap-sm">
          <IconButton
            size="xs"
            variant="ghost"
            label="Back to the list"
            className="@[640px]:hidden"
            icon={<ChevronLeft className={ICON} strokeWidth={1.5} aria-hidden />}
            onClick={onBack}
          />
          <h2 className="m-0 truncate text-title text-fg">{saved ? <ServerText text={saved.name} /> : "New configuration"}</h2>
        </div>
        <div className="flex shrink-0 flex-wrap items-center gap-xs">
          {saved ? (
            <>
              <Button
                size="sm"
                variant="ghost"
                disabled={withheld || busy}
                icon={<Trash2 className={ICON} strokeWidth={1.5} aria-hidden />}
                onClick={() => setDeleting(true)}
              >
                Delete
              </Button>
              <Button
                size="sm"
                variant="bordered"
                busy={duplicate.isPending}
                disabled={withheld || save.isPending}
                icon={<Copy className={ICON} strokeWidth={1.5} aria-hidden />}
                onClick={() => void doDuplicate()}
              >
                Duplicate
              </Button>
              <span aria-hidden className="mx-xs h-[var(--control-xs)] w-px bg-border-subtle" />
            </>
          ) : null}
          <Button size="sm" variant="primary" type="submit" form={formId} busy={save.isPending} disabled={withheld || (saved !== undefined && !dirty)}>
            Save
          </Button>
        </div>
      </div>
      <ScrollArea className="min-h-0 flex-1" viewportClassName="px-lg py-lg">
        <div className="mx-auto flex w-full max-w-[560px] flex-col gap-lg">
          {saveError ? <Banner kind="danger" message={saveError} dismissible onDismiss={() => setSaveError(null)} /> : null}
          {agentAsk}
          {saved ? <AgentDiff changes={changes} clearsSecret={agentClearsSecret} secretName={draft.auth === "password" ? "password" : "passphrase"} /> : null}
          <SshForm
            draft={draft}
            onDraft={editDraft}
            agentFilled={filled}
            agentHidden={initial?.hidden}
            agentSecretNote={
              agent ? <AgentSecretNote secretName={draft.auth === "password" ? "password" : "passphrase"} host={draft.host} port={draft.port} /> : undefined
            }
            existing={saved !== undefined}
            configs={configs}
            errors={errors}
            showErrors={showErrors}
            disabled={withheld || save.isPending}
            workspaceName={workspaceName}
            pickKeyFile={pickKeyFileBridge()}
            onSubmit={() => void submit()}
            formId={formId}
          />
          <SshTestPanel config={saved} configs={configs} dirty={dirty} disabled={withheld || busy} controls={controls} />
        </div>
      </ScrollArea>
      {deleting && saved ? (
        <SshDeleteDialog
          config={saved}
          workspaceId={workspaceId}
          onClose={() => setDeleting(false)}
          onDeleted={() => {
            setDeleting(false);
            onDeleted();
          }}
        />
      ) : null}
    </div>
  );
}

function SshView({ pane }: SlotProps) {
  const chrome = useSlotChrome();
  const workspaceId = pane.workspaceId ?? "";
  const workspaces = useWorkspaces();
  const workspaceName = workspaces.data?.find((w) => w.id === workspaceId)?.name ?? "";
  const list = useSshConfigs(workspaceId);
  const configs = list.data?.configs ?? [];
  const withheld = list.data?.detailsWithheld ?? false;
  const [selection, setSelection] = useState<Selection | null>(null);
  const [importing, setImporting] = useState(false);
  // Narrow slots: true while the editor is the pane showing.
  const [editorOpen, setEditorOpen] = useState(false);
  const [nonce, setNonce] = useState(0);
  const [unsaved, setUnsaved] = useState(false);
  // What the user asked for while the form held unsaved changes; it runs once they agree to leave them.
  const [pending, setPending] = useState<(() => void) | null>(null);
  const leaving = (action: () => void) => (unsaved ? setPending(() => action) : action());

  const selectedConfig = selection?.kind === "config" ? configs.find((c) => c.id === selection.id) : undefined;
  // With nothing chosen the first configuration is open, so the screen is never a list beside a blank pane.
  const current: SshConfigVM | undefined = selection?.kind === "new" ? undefined : (selectedConfig ?? configs[0]);
  const creating = selection?.kind === "new";

  const startNew = (seed?: SshDraft) =>
    leaving(() => {
      setNonce((n) => n + 1);
      setSelection({ kind: "new", seed: seed ?? emptySshDraft(workspaceId), nonce: nonce + 1 });
      setEditorOpen(true);
    });
  const open = (config: SshConfigVM) => {
    setSelection({ kind: "config", id: config.id });
    setEditorOpen(true);
  };
  const imported = (candidate: SshImportCandidateVM) => {
    setImporting(false);
    startNew(draftFromCandidate(candidate, configs, workspaceId));
  };

  const empty = list.data !== undefined && configs.length === 0 && !creating;

  // An agent's request (FUG-303). With nothing chosen the screen shows the first configuration, but that is not a choice
  // the user made: a draft meant for a new configuration must not land there unless the user has edited it.
  const baseKey = creating && selection?.kind === "new" ? `new-${selection.nonce}` : (current?.id ?? "none");
  const chosen = selection?.kind === "config" || (current !== undefined && unsaved);
  const agent = useSshAgentRequests({
    workspaceId,
    ready: list.data !== undefined && !withheld,
    configs,
    target: creating ? "new" : chosen ? "existing" : "none",
    currentId: creating ? undefined : current?.id,
    unsaved,
    baseKey,
    openItem: (id) => {
      setSelection({ kind: "config", id });
      setEditorOpen(true);
    },
    freshNew: () => {
      const next = nonce + 1;
      setNonce(next);
      setSelection({ kind: "new", seed: emptySshDraft(workspaceId), nonce: next });
      setEditorOpen(true);
      return `new-${next}`;
    },
  });

  const headerExtras = (
    <div className="flex shrink-0 items-center gap-xs">
      <Tooltip content="Import from ~/.ssh/config" side="bottom">
        <IconButton
          size="xs"
          variant="ghost"
          label="Import from ~/.ssh/config"
          disabled={withheld}
          icon={<FileInput className={`${ICON} text-icon-muted`} strokeWidth={1.5} aria-hidden />}
          onClick={() => setImporting(true)}
        />
      </Tooltip>
    </div>
  );

  // Before the user agrees to replace a saved item's form, show what the draft would change in it (UIA-15).
  const asked = agent.ask?.currentId === undefined ? undefined : configs.find((c) => c.id === agent.ask?.currentId);
  const preview = agent.ask && asked ? previewSshDraft(asked, agent.ask.request.draft, configs) : undefined;
  const askPreview = preview ? (
    <AgentDiff changes={preview.changes} clearsSecret={preview.clearsSecret} secretName={asked?.auth === "password" ? "password" : "passphrase"} />
  ) : undefined;

  const askCard = agent.ask ? (
    <AgentReplaceCard
      sessionLabel={agent.ask.request.sessionLabel}
      reason={agent.ask.reason}
      onReplace={agent.replace}
      onKeep={agent.keep}
      preview={askPreview}
    />
  ) : undefined;

  const seed: SshDraft | null = creating && selection?.kind === "new" ? selection.seed : current ? draftFromConfig(current) : null;
  // Locked, the host sends names only and the form is blank: the editor starts over when the vault unlocks, so it shows the real details.
  const editorKey = `${baseKey}:${withheld ? "locked" : "open"}:${agent.application?.request.requestId ?? ""}`;

  return (
    <>
      <SlotContainer
        chrome={chrome}
        headerExtras={headerExtras}
        layout="flush"
        // The panes scroll themselves (the list, and the form under its Save bar); the slot body must not scroll them away together.
        scroll="virtual"
        loading={list.isLoading}
        error={list.error ? sshFailureText(list.error) : null}
        onRetry={list.refetch}
        empty={empty}
        emptyProps={{
          testId: "ssh-empty",
          icon: <Server className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
          title: "No SSH configurations yet",
          description: "A configuration holds a server, a user and how to sign in. Database connections can share it to reach a server behind a bastion.",
          action: (
            <>
              <Button size="sm" variant="primary" icon={<Plus className={ICON} strokeWidth={1.5} aria-hidden />} onClick={() => startNew()}>
                New configuration
              </Button>
              <Button size="sm" variant="bordered" icon={<FileInput className={ICON} strokeWidth={1.5} aria-hidden />} onClick={() => setImporting(true)}>
                Import from ~/.ssh/config
              </Button>
            </>
          ),
        }}
        banner={
          withheld || agent.entry?.bannerOpen ? (
            <div className="flex flex-col gap-sm">
              {withheld ? (
                <Banner kind="warning" message="The vault is locked, so only names are shown. Unlock it to see the details and to make changes." />
              ) : null}
              <AgentBanner entry={agent.entry} />
            </div>
          ) : undefined
        }
      >
        <div className="@container flex min-h-0 flex-1" data-testid="ssh-slot" data-part="ssh-slot">
          <SshList
            configs={configs}
            detailsWithheld={withheld}
            selectedId={current?.id}
            creating={creating}
            onSelect={(id) =>
              leaving(() => {
                setSelection({ kind: "config", id });
                setEditorOpen(true);
              })
            }
            onNew={() => startNew()}
            className={cn("w-full border-border-subtle @[640px]:w-[260px] @[640px]:shrink-0 @[640px]:border-e", editorOpen ? "hidden @[640px]:flex" : "flex")}
          />
          <div className={cn("min-w-0 flex-1 flex-col", editorOpen ? "flex" : "hidden @[640px]:flex")}>
            {seed ? (
              <SshEditor
                key={editorKey}
                seed={seed}
                saved={creating ? undefined : current}
                configs={configs}
                workspaceId={workspaceId}
                workspaceName={workspaceName}
                withheld={withheld}
                onSaved={open}
                onDuplicated={open}
                onDeleted={() => {
                  setSelection(null);
                  setEditorOpen(false);
                }}
                onBack={() => setEditorOpen(false)}
                onUnsavedChange={setUnsaved}
                agent={agent.application ?? undefined}
                agentAsk={askCard}
              />
            ) : (
              <p className="m-0 flex flex-1 items-center justify-center p-xl text-small text-fg-muted">Select a configuration, or create one.</p>
            )}
          </div>
        </div>
      </SlotContainer>
      {importing ? <SshImportDialog onPick={imported} onClose={() => setImporting(false)} /> : null}
      {pending ? (
        <Dialog
          open
          onOpenChange={(open) => {
            if (!open) setPending(null);
          }}
          variant="confirm"
          title="Discard your changes?"
          description="This configuration has changes that are not saved. Leaving it throws them away."
          primaryLabel="Discard changes"
          cancelLabel="Keep editing"
          onPrimary={() => {
            const go = pending;
            setPending(null);
            setUnsaved(false);
            go();
          }}
          onCancel={() => setPending(null)}
        />
      ) : null}
    </>
  );
}
