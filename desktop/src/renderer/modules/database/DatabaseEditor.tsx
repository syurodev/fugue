// The connection form (FUG-291): a header with Delete, Duplicate and Save, the warnings the draft earns, four tabs, and the
// connection test. The draft changes only through `patchDraft`, so the agent prefill that follows (FUG-303) uses the same one setter
// and the same cross-field rules. The password and the key password are write-only and cleared after a save.

import { Copy, Trash2 } from "lucide-react";
import { type ComponentType, useCallback, useEffect, useId, useMemo, useState } from "react";
import { Banner, Button, ScrollArea, ServerText, ShadcnTabs, ShadcnTabsContent, ShadcnTabsList, ShadcnTabsTrigger, Tooltip } from "../../../kit";
import { classifyDbError, type DbConnectionVM, type DbParsedUrlVM, dbFailureText, useDbCall, useSshConfigs } from "../../data";
import { AdvancedTab } from "./AdvancedTab";
import { DeleteConnectionDialog } from "./DbDialogs";
import { DbTestPanel } from "./DbTestPanel";
import { type DbTabId, useEngines } from "./engines";
import { GeneralTab } from "./GeneralTab";
import { envLabelError } from "./model/databaseLabels";
import {
  applyParsedUrl,
  type DbDraft,
  type DbDraftPatch,
  draftFromConnection,
  draftWarnings,
  dropPendingAfterFailure,
  hasDbErrors,
  isDbDirty,
  PENDING_DROPPED_TEXT,
  patchDraft,
  secretsOf,
  toConnection,
  validateDbDraft,
} from "./model/databaseModel";
import { SchemasTab } from "./SchemasTab";
import { type SshPickerProps, SshSslTab } from "./SshSslTab";
import { useDbTest } from "./useDbTest";

export interface DatabaseEditorProps {
  readonly seed: DbDraft;
  readonly saved: DbConnectionVM | undefined;
  readonly workspaceId: string;
  readonly workspaceName: string;
  readonly withheld: boolean;
  readonly SshPicker: ComponentType<SshPickerProps>;
  readonly pickFile: (() => Promise<string | null>) | undefined;
  readonly onSaved: (connection: DbConnectionVM) => void;
  readonly onDuplicated: (connection: DbConnectionVM) => void;
  readonly onDeleted: () => void;
  /** Whether the form holds changes the user has not saved: the slot asks before it leaves them behind. */
  readonly onUnsavedChange: (unsaved: boolean) => void;
}

const TAB_LABEL: Readonly<Record<DbTabId, string>> = { general: "General", ssh: "SSH/SSL", schemas: "Schemas", advanced: "Advanced" };

export function DatabaseEditor({
  seed,
  saved,
  workspaceId,
  workspaceName,
  withheld,
  SshPicker,
  pickFile,
  onSaved,
  onDuplicated,
  onDeleted,
  onUnsavedChange,
}: DatabaseEditorProps) {
  const [draft, setDraft] = useState<DbDraft>(seed);
  const engines = useEngines();
  const [tab, setTab] = useState<DbTabId>("general");
  const [showErrors, setShowErrors] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [nameTaken, setNameTaken] = useState<string | null>(null);
  const [deleting, setDeleting] = useState(false);
  // What the form was last saved as: a new form that was just saved is a saved one, so leaving it asks nothing.
  const [justSaved, setJustSaved] = useState<DbConnectionVM | undefined>(undefined);
  const save = useDbCall((actions, input: Parameters<typeof actions.save>[0]) => actions.save(input));
  const duplicate = useDbCall((actions, c: DbConnectionVM) => actions.duplicate(c.id, workspaceId));
  const ssh = useSshConfigs(workspaceId);
  const formId = useId();

  const patch = useCallback((p: DbDraftPatch) => setDraft((d) => patchDraft(d, p, engines)), [engines]);
  const onUrlParsed = useCallback((parsed: DbParsedUrlVM) => setDraft((d) => applyParsedUrl(d, parsed, engines)), [engines]);

  const errors = {
    ...validateDbDraft(draft, ssh.data?.configs.map((c) => ({ id: c.id, scope: c.scope })) ?? [], engines),
    ...(nameTaken !== null && nameTaken === draft.name ? { name: "Another connection in this scope already uses that name." } : {}),
  };
  const warnings = draftWarnings(draft, engines);
  const spec = engines.get(draft.engine);
  // A tab shows when the engine has it; a driver switch that removes the open tab goes back to General.
  const tabs = spec.tabs;
  const shownTab = tabs.includes(tab) ? tab : "general";
  const baseline = justSaved ?? saved;
  const dirty = isDbDirty(draft, baseline, engines);
  // A new form counts as changed once it differs from what it started with.
  const unsaved = baseline ? dirty : JSON.stringify(draft) !== JSON.stringify(seed);
  useEffect(() => {
    onUnsavedChange(unsaved);
    return () => onUnsavedChange(false);
  }, [unsaved, onUnsavedChange]);
  const busy = save.isPending || duplicate.isPending;
  // The label has no default: Save stays off until the user chooses one.
  const needsLabel = envLabelError(draft.envLabel) !== undefined;

  // A test belongs to what is on screen: any change to the settings starts it over. Secrets are not part of the key.
  const settingsKey = useMemo(() => JSON.stringify([toConnection(draft, engines), draft.pendingId !== ""]), [draft, engines]);
  const test = useDbTest(workspaceId, settingsKey);
  const testBlocked = withheld
    ? "The vault is locked."
    : errors.host || errors.port || errors.user || errors.sshConfig
      ? "Fill in the host, the port and the user to test."
      : null;

  const submit = async () => {
    setShowErrors(true);
    setSaveError(null);
    if (hasDbErrors(errors) || busy || withheld) return;
    const connection = toConnection(draft, engines);
    if (!connection) return;
    const secrets = secretsOf(draft, engines);
    try {
      const result = await save.run({ connection, ...secrets, clearPassword: draft.clearPassword, clearKeyPassword: draft.clearKeyPassword });
      // Both secret fields are empty again, whatever was typed: the host never sends one back.
      setDraft(draftFromConnection(result, engines));
      setJustSaved(result);
      setShowErrors(false);
      onSaved(result);
    } catch (error) {
      const failure = classifyDbError(error);
      const dropped = dropPendingAfterFailure(draft, failure.kind);
      if (failure.kind === "name_taken") setNameTaken(draft.name);
      else if (dropped) {
        // The host refused the held URL password: the connection changed since the paste, or the handle expired.
        setDraft(dropped);
        setSaveError(PENDING_DROPPED_TEXT);
      } else setSaveError(dbFailureText(failure));
    }
  };

  const runTest = () => {
    const connection = toConnection(draft, engines);
    if (connection) test.run(connection, secretsOf(draft, engines));
  };

  const doDuplicate = async () => {
    if (!saved) return;
    setSaveError(null);
    try {
      onDuplicated(await duplicate.run(saved));
    } catch (error) {
      setSaveError(dbFailureText(classifyDbError(error)));
    }
  };

  const tabErrors: Readonly<Record<DbTabId, boolean>> = {
    general: Boolean(errors.name || errors.host || errors.port || errors.user || errors.envLabel),
    ssh: Boolean(errors.sshConfig || errors.caPath || errors.certPath || errors.keyPath),
    schemas: Boolean(errors.schemaFilter),
    advanced: Boolean(errors.sensitive),
  };
  const mark = (id: DbTabId) =>
    showErrors && tabErrors[id] ? (
      <span className="ms-xs inline-flex size-1.5 rounded-full bg-status-danger">
        <span className="sr-only">has errors</span>
      </span>
    ) : null;
  const off = withheld || save.isPending;

  return (
    <div data-part="db-editor" className="flex min-h-0 min-w-0 flex-1 flex-col">
      <div className="flex flex-wrap items-center justify-between gap-sm border-b border-border-subtle px-lg py-md">
        <h2 className="m-0 min-w-0 truncate text-title text-fg">{saved ? <ServerText text={saved.name} /> : "New connection"}</h2>
        <div className="flex shrink-0 flex-wrap items-center gap-xs">
          {saved ? (
            <>
              <Button
                size="sm"
                variant="ghost"
                disabled={withheld || busy}
                icon={<Trash2 className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
                onClick={() => setDeleting(true)}
              >
                Delete
              </Button>
              <Tooltip content={dirty ? "Save or discard changes first" : "Duplicate this connection"} side="bottom">
                {/* The span carries the tooltip: a disabled button receives no pointer events. */}
                <span className="inline-flex">
                  <Button
                    size="sm"
                    variant="bordered"
                    busy={duplicate.isPending}
                    disabled={withheld || save.isPending || dirty}
                    icon={<Copy className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
                    onClick={() => void doDuplicate()}
                  >
                    Duplicate
                  </Button>
                </span>
              </Tooltip>
              <span aria-hidden className="mx-xs h-[var(--control-xs)] w-px bg-border-subtle" />
            </>
          ) : null}
          {needsLabel ? (
            <span data-part="db-label-hint" className="text-small text-fg-muted">
              Choose an environment label to save.
            </span>
          ) : null}
          <Button
            size="sm"
            variant="primary"
            type="submit"
            form={formId}
            busy={save.isPending}
            disabled={withheld || needsLabel || (saved !== undefined && !dirty)}
          >
            Save
          </Button>
        </div>
      </div>
      <ScrollArea className="min-h-0 flex-1" viewportClassName="px-lg py-lg">
        <form
          id={formId}
          data-part="db-form"
          autoComplete="off"
          className="@container mx-auto flex w-full max-w-[640px] flex-col gap-lg"
          onSubmit={(event) => {
            event.preventDefault();
            void submit();
          }}
        >
          {saveError ? <Banner kind="danger" message={saveError} dismissible onDismiss={() => setSaveError(null)} /> : null}
          {warnings.map((w) => (
            <Banner key={w.code} kind="warning" message={w.text} />
          ))}
          <ShadcnTabs value={shownTab} onValueChange={(next) => setTab(next as DbTabId)}>
            <ShadcnTabsList variant="line" aria-label="Connection settings">
              {tabs.map((id) => (
                <ShadcnTabsTrigger key={id} value={id}>
                  {TAB_LABEL[id]}
                  {mark(id)}
                </ShadcnTabsTrigger>
              ))}
            </ShadcnTabsList>
            {tabs.includes("general") ? (
              <ShadcnTabsContent value="general" className="pt-lg">
                <GeneralTab
                  draft={draft}
                  patch={patch}
                  onUrlParsed={onUrlParsed}
                  errors={errors}
                  showErrors={showErrors}
                  disabled={off}
                  workspaceName={workspaceName}
                />
              </ShadcnTabsContent>
            ) : null}
            {tabs.includes("ssh") ? (
              <ShadcnTabsContent value="ssh" className="pt-lg">
                <SshSslTab draft={draft} patch={patch} errors={errors} showErrors={showErrors} disabled={off} SshPicker={SshPicker} pickFile={pickFile} />
              </ShadcnTabsContent>
            ) : null}
            {tabs.includes("schemas") && spec.supportsSchemas ? (
              <ShadcnTabsContent value="schemas" className="pt-lg">
                <SchemasTab draft={draft} patch={patch} disabled={off} />
              </ShadcnTabsContent>
            ) : null}
            {tabs.includes("advanced") ? (
              <ShadcnTabsContent value="advanced" className="pt-lg">
                <AdvancedTab draft={draft} patch={patch} errors={errors} showErrors={showErrors} disabled={off} />
              </ShadcnTabsContent>
            ) : null}
          </ShadcnTabs>
          <DbTestPanel draft={draft} disabled={withheld || busy} blockedReason={testBlocked} controls={test} onRun={runTest} />
        </form>
      </ScrollArea>
      {deleting && saved ? (
        <DeleteConnectionDialog
          conn={saved}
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
