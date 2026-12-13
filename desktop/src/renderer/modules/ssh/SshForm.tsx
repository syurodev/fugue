// The right pane's form (FUG-287). It edits a draft; Save, Test and the rest live in the slot. The passphrase or
// password field is write-only: it starts empty, the host never sends a secret back, and it is cleared after a save.
// The key file is chosen in the operating system's dialog and only its path is shown; the renderer never reads it.

import { FolderOpen } from "lucide-react";
import type { ReactNode } from "react";
import { Button, Select, ShadcnTabs, ShadcnTabsList, ShadcnTabsTrigger, TextField } from "../../../kit";
import { AgentMarker } from "../../agentui";
import {
  AUTH_LABEL,
  jumpChoices,
  SAVE_MODE_LABEL,
  type SshAuthVM,
  type SshConfigVM,
  type SshDraft,
  type SshDraftErrors,
  type SshSaveModeVM,
  secretFieldOf,
  secretLabel,
  secretNotice,
  withAuth,
  withSaveMode,
} from "../../data";

export interface SshFormProps {
  readonly draft: SshDraft;
  readonly onDraft: (next: SshDraft) => void;
  /** Whether the draft is a saved configuration: its scope can no longer change. */
  readonly existing: boolean;
  readonly configs: readonly SshConfigVM[];
  readonly errors: SshDraftErrors;
  /** Errors are shown once the user tried to save. */
  readonly showErrors: boolean;
  readonly disabled: boolean;
  readonly workspaceName: string;
  /** The key file chooser of the preload bridge; absent in a browser preview, where the path is typed. */
  readonly pickKeyFile: (() => Promise<string | null>) | undefined;
  readonly onSubmit: () => void;
  /** The id of this form: the Save button in the slot header names it, so Enter in a field saves. */
  readonly formId: string;
  /** The adapter's names of the fields an agent filled and the user has not edited: each shows a marker (FUG-303). */
  readonly agentFilled?: ReadonlySet<string>;
  /** Of those, the fields whose value held hidden characters, which are shown as `<U+XXXX>`. */
  readonly agentHidden?: ReadonlySet<string>;
  /** An agent opened this form: the password field says it waits for the user, and says where the secret goes. */
  readonly agentSecretNote?: ReactNode;
}

const NO_JUMP = "none";
const AUTHS: readonly SshAuthVM[] = ["key_file", "agent", "password"];
const SAVE_MODES: readonly SshSaveModeVM[] = ["forever", "until_restart", "never"];

const SECRET_HELPER: Readonly<Record<SshSaveModeVM, string>> = {
  forever: "Kept encrypted in the vault.",
  until_restart: "Kept in memory until the host restarts or the vault locks.",
  never: "Never kept. Fugue asks each time you connect.",
};

export function SshForm({
  draft,
  onDraft,
  existing,
  configs,
  errors,
  showErrors,
  disabled,
  workspaceName,
  pickKeyFile,
  onSubmit,
  formId,
  agentFilled,
  agentHidden,
  agentSecretNote,
}: SshFormProps) {
  // The Port column is narrow: its marker is the icon alone, named for screen readers.
  const mark = (field: string) =>
    agentFilled?.has(field) ? <AgentMarker field={field} hidden={agentHidden?.has(field) === true} compact={field === "port"} /> : undefined;
  const err = (key: keyof SshDraftErrors) => (showErrors ? errors[key] : undefined);
  const set = (patch: Partial<SshDraft>) => onDraft({ ...draft, ...patch });
  const secretField = secretFieldOf(draft);
  const jumps = jumpChoices(configs, draft.id);
  const jumpMissing = draft.proxyJumpId !== "" && !jumps.some((c) => c.id === draft.proxyJumpId);

  const choose = async () => {
    const path = await pickKeyFile?.();
    if (path) set({ keyPath: path });
  };

  return (
    <form
      id={formId}
      data-part="ssh-form"
      className="flex flex-col gap-lg"
      autoComplete="off"
      onSubmit={(event) => {
        event.preventDefault();
        onSubmit();
      }}
    >
      <TextField
        label="Name"
        labelAdornment={mark("name")}
        value={draft.name}
        onValueChange={(name) => set({ name })}
        error={err("name")}
        disabled={disabled}
        placeholder="Staging bastion"
      />

      <div className="grid grid-cols-[minmax(0,1fr)_96px] gap-md">
        <TextField
          label="Host"
          labelAdornment={mark("host")}
          value={draft.host}
          onValueChange={(host) => set({ host })}
          error={err("host")}
          disabled={disabled}
          placeholder="bastion.example.internal"
        />
        <TextField
          label="Port"
          labelAdornment={mark("port")}
          variant="number"
          value={draft.port}
          onValueChange={(port) => set({ port })}
          error={err("port")}
          disabled={disabled}
        />
      </div>

      <TextField
        label="User"
        labelAdornment={mark("user")}
        value={draft.user}
        onValueChange={(user) => set({ user })}
        error={err("user")}
        disabled={disabled}
        placeholder="deploy"
      />

      <div className="flex flex-col gap-xs">
        <span className="text-label text-fg">
          Authentication
          {mark("auth")}
        </span>
        <ShadcnTabs className="gap-0" value={draft.auth} onValueChange={(next) => onDraft(withAuth(draft, next as SshAuthVM))}>
          <ShadcnTabsList aria-label="Authentication">
            {AUTHS.map((auth) => (
              <ShadcnTabsTrigger key={auth} value={auth} disabled={disabled}>
                {AUTH_LABEL[auth]}
              </ShadcnTabsTrigger>
            ))}
          </ShadcnTabsList>
        </ShadcnTabs>
      </div>

      {draft.auth === "key_file" ? (
        <div data-part="ssh-key-file" className="flex flex-col gap-xs">
          <div className="flex items-end gap-sm">
            <div className="min-w-0 flex-1">
              {pickKeyFile ? (
                // Read-only: the path is chosen in the operating system's dialog, and the renderer never reads the file.
                <TextField
                  label="Private key file"
                  labelAdornment={mark("key_path")}
                  readOnly
                  value={draft.keyPath}
                  error={err("keyPath")}
                  helper="Fugue stores the path only, never the file's content."
                  disabled={disabled}
                  placeholder="No file chosen"
                />
              ) : (
                <TextField
                  label="Private key file"
                  labelAdornment={mark("key_path")}
                  value={draft.keyPath}
                  onValueChange={(keyPath) => set({ keyPath })}
                  error={err("keyPath")}
                  helper="Fugue stores the path only, never the file's content."
                  disabled={disabled}
                  placeholder="~/.ssh/id_ed25519"
                />
              )}
            </div>
            {pickKeyFile ? (
              <Button
                variant="bordered"
                disabled={disabled}
                icon={<FolderOpen className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
                onClick={() => void choose()}
              >
                Choose file…
              </Button>
            ) : null}
          </div>
        </div>
      ) : null}

      {secretField === "write" ? (
        <div data-part="ssh-secret" className="flex flex-col gap-xs">
          <TextField
            label={secretLabel(draft.auth)}
            variant="secret"
            noReveal
            value={draft.secret}
            onValueChange={(secret) => set({ secret, clearSecret: false, clearReason: "" })}
            placeholder={
              draft.hasSecret && !draft.clearSecret
                ? "A secret is stored. Type to replace it."
                : draft.auth === "password"
                  ? agentSecretNote
                    ? "Type the password"
                    : "Enter the password"
                  : "Leave empty if the key has none"
            }
            helper={SECRET_HELPER[draft.saveMode]}
            disabled={disabled}
          />
          {agentSecretNote}
          {existing && draft.hasSecret ? (
            <div className="flex items-center gap-sm">
              <Button
                size="xs"
                variant="ghost"
                aria-pressed={draft.clearSecret}
                disabled={disabled}
                onClick={() => set({ clearSecret: !draft.clearSecret, clearReason: "", secret: "" })}
              >
                {draft.clearSecret ? "Keep the stored secret" : "Remove the stored secret"}
              </Button>
              {draft.clearSecret && draft.clearReason === "" ? <span className="text-small text-fg-muted">It is removed when you save.</span> : null}
            </div>
          ) : null}
        </div>
      ) : null}

      {secretNotice(draft) ? (
        <p data-part="ssh-secret-notice" role="status" className="m-0 text-small text-status-warning">
          {secretNotice(draft)}
        </p>
      ) : null}

      {secretField !== "none" ? (
        <Select
          label={draft.auth === "password" ? "Remember the password" : "Remember the passphrase"}
          labelAdornment={mark("save_mode")}
          block
          value={draft.saveMode}
          onValueChange={(next) => next && onDraft(withSaveMode(draft, next as SshSaveModeVM))}
          options={SAVE_MODES.map((mode) => ({ value: mode, label: SAVE_MODE_LABEL[mode] }))}
          helper={secretField === "asked_each_time" ? SECRET_HELPER.never : undefined}
          disabled={disabled}
        />
      ) : null}

      <Select
        label="ProxyJump"
        labelAdornment={mark("proxy_jump")}
        block
        value={draft.proxyJumpId === "" ? NO_JUMP : draft.proxyJumpId}
        onValueChange={(next) => set({ proxyJumpId: next === NO_JUMP || next === null ? "" : next })}
        options={[
          { value: NO_JUMP, label: "None" },
          ...jumps.map((c) => ({ value: c.id, label: c.name })),
          ...(jumpMissing ? [{ value: draft.proxyJumpId, label: "Unavailable configuration" }] : []),
        ]}
        helper="Connect through another configuration. Only one level is allowed."
        disabled={disabled}
      />

      <div className="flex flex-col gap-xs">
        <span className="text-label text-fg">
          Scope
          {mark("scope")}
        </span>
        {existing ? (
          // A saved configuration's scope cannot change: plain text reads better than a disabled control with faded labels.
          <p data-part="ssh-scope-fixed" className="m-0 text-body text-fg">
            {draft.scope === "workspace" ? (workspaceName === "" ? "Workspace" : `Workspace · ${workspaceName}`) : "Global"}
            <span className="text-fg-muted"> · cannot change after saving</span>
          </p>
        ) : (
          <ShadcnTabs className="gap-0" value={draft.scope} onValueChange={(next) => set({ scope: next === "workspace" ? "workspace" : "global" })}>
            <ShadcnTabsList aria-label="Scope">
              <ShadcnTabsTrigger value="global" disabled={disabled}>
                Global
              </ShadcnTabsTrigger>
              <ShadcnTabsTrigger value="workspace" disabled={disabled || draft.workspaceId === ""}>
                {workspaceName === "" ? "Workspace" : `Workspace · ${workspaceName}`}
              </ShadcnTabsTrigger>
            </ShadcnTabsList>
          </ShadcnTabs>
        )}
        {err("scope") ? <span className="text-small text-status-danger">{err("scope")}</span> : null}
      </div>
    </form>
  );
}
