import { KeyRound } from "lucide-react";
import { Checkbox, Select, ShadcnTabs, ShadcnTabsContent, ShadcnTabsList, ShadcnTabsTrigger, TextField } from "../../../kit";
import type { InteractionQuestionVM } from "../../data";
import { type SecretMetaVM, secretsForScope } from "../../data";
import { type QuestionDraft, questionTextError } from "./inboxHelpers";

export interface InboxSecretQuestionProps {
  readonly question: InteractionQuestionVM;
  readonly draft: QuestionDraft;
  readonly secrets: readonly SecretMetaVM[];
  readonly workspaceId: string;
  readonly vaultUnlocked: boolean;
  readonly busy: boolean;
  readonly requiresSecretReentry?: boolean;
  readonly onChange: (next: QuestionDraft) => void;
}

export function InboxSecretQuestion({
  question,
  draft,
  secrets,
  workspaceId,
  vaultUnlocked,
  busy,
  requiresSecretReentry = false,
  onChange,
}: InboxSecretQuestionProps) {
  const scopedSecrets = secretsForScope(secrets, workspaceId);
  const hasSavedSecrets = scopedSecrets.length > 0;
  const selectOptions = scopedSecrets.map((s) => ({
    value: s.secretId,
    label: s.scopeKind === "workspace" ? `${s.name} (Workspace)` : `${s.name} (Global)`,
  }));
  const valueError = questionTextError(question, draft);

  return (
    <div data-part="inbox-secret" className="flex flex-col gap-md rounded-lg border border-border-subtle bg-canvas-bg p-md">
      <div className="flex items-center gap-xs text-small font-medium text-fg">
        <KeyRound className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
        <span>Secret answer</span>
      </div>

      <ShadcnTabs
        className="gap-0"
        value={draft.secretMode}
        onValueChange={(next) => {
          const mode = next === "pick" ? "pick" : "enter";
          onChange({
            ...draft,
            secretMode: mode,
            // Clear any unsent secret text when switching away from manual entry.
            secretText: mode === "pick" ? "" : draft.secretText,
          });
        }}
      >
        <ShadcnTabsList>
          <ShadcnTabsTrigger value="enter" disabled={busy}>
            Enter value
          </ShadcnTabsTrigger>
          <ShadcnTabsTrigger value="pick" disabled={busy || !hasSavedSecrets}>
            From Secret Store
          </ShadcnTabsTrigger>
        </ShadcnTabsList>

        <ShadcnTabsContent value="enter" className="flex flex-col gap-md pt-md">
          <TextField
            label="Secret value"
            variant="secret"
            noReveal
            value={draft.secretText}
            onValueChange={(secretText) => onChange({ ...draft, secretText })}
            placeholder="Enter secret value"
            helper={
              requiresSecretReentry && draft.secretText === ""
                ? "Previous value was cleared after sending. Re-enter the secret value to retry."
                : "Write-only masked input; cleared from memory immediately after sending."
            }
            error={valueError}
            disabled={busy}
          />

          <div className="flex flex-col gap-xs">
            <Checkbox
              label="Save to Secret Store"
              checked={draft.saveSecret}
              onCheckedChange={(saveSecret) => onChange({ ...draft, saveSecret })}
              disabled={busy || !vaultUnlocked}
            />
            {!vaultUnlocked ? <span className="text-caption text-fg-muted">Unlock the vault to save secrets to the store.</span> : null}
          </div>

          {draft.saveSecret ? (
            <div className="flex flex-col gap-md rounded-md border border-border-subtle bg-surface-base p-md">
              <TextField
                label="Secret name"
                value={draft.saveSecretName}
                onValueChange={(saveSecretName) => onChange({ ...draft, saveSecretName })}
                placeholder="API_TOKEN"
                disabled={busy}
              />

              <div className="flex flex-col gap-xs">
                <span className="text-label text-fg">Scope</span>
                <ShadcnTabs
                  className="gap-0"
                  value={draft.saveScopeKind}
                  onValueChange={(next) => onChange({ ...draft, saveScopeKind: next === "workspace" ? "workspace" : "global" })}
                >
                  <ShadcnTabsList>
                    <ShadcnTabsTrigger value="global" disabled={busy}>
                      Global
                    </ShadcnTabsTrigger>
                    <ShadcnTabsTrigger value="workspace" disabled={busy || workspaceId === ""}>
                      Workspace
                    </ShadcnTabsTrigger>
                  </ShadcnTabsList>
                </ShadcnTabs>
              </div>
            </div>
          ) : null}
        </ShadcnTabsContent>

        <ShadcnTabsContent value="pick" className="pt-md">
          <Select
            label="Saved secret"
            placeholder="Choose a secret…"
            helper={
              hasSavedSecrets
                ? "Host decrypts and relays the selected secret directly without exposing plaintext."
                : "No saved secrets available in the Secret Store."
            }
            options={selectOptions}
            value={draft.selectedSecretId || null}
            onValueChange={(selectedSecretId) => onChange({ ...draft, selectedSecretId: selectedSecretId ?? "" })}
            disabled={busy || !hasSavedSecrets}
            block
          />
        </ShadcnTabsContent>
      </ShadcnTabs>
    </div>
  );
}
