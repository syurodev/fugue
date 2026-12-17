// The request editor (FUG-352, api-client.mdx §10): the URL bar, the Params, Headers, Auth, Body and Settings tabs, save with the stamp,
// Send and Cancel, and the response placeholder. One request file is open here; leaving it with unsaved edits asks (ApiSlot). The
// renderer sends nothing itself: Send is a call to the host, which makes the request.

import { Save } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { Banner, Button, ShadcnTabs, ShadcnTabsContent, ShadcnTabsList, ShadcnTabsTrigger, Spinner, type TemplateVariables } from "../../../../kit";
import { type ApiRequestDraftVM, apiFailureText, useActiveEnvironment, useApiCollections, useApiEnvironments } from "../../../data";
import { notifyUnsaved, registerUnsaved, useOptionalSlotActions, useSlotShortcut } from "../../../slot";
import type { ApiScope } from "../useApiScope";
import { apiViewStore } from "../viewStore";
import { AuthTab } from "./AuthTab";
import { BodyTab } from "./BodyTab";
import { ApprovalDialog, WarnDialog } from "./ConfirmDialogs";
import { KeyValueTable } from "./KeyValueTable";
import { type NoticeFix, noticeFor } from "./model/failureNotice";
import { describeVariable, folderChain, indexOf } from "./model/variables";
import { ResponsePlaceholder } from "./ResponsePlaceholder";
import { SendNoticeView } from "./SendNoticeView";
import { SettingsTab } from "./SettingsTab";
import { UrlBar } from "./UrlBar";
import { useRequestDoc } from "./useRequestDoc";
import { useSendFlow } from "./useSendFlow";
import { useWorkspacePick } from "./useWorkspacePick";

const ICON = "size-[var(--icon-sm)]";

type TabId = "params" | "headers" | "auth" | "body" | "settings";

const countOn = (rows: readonly { readonly enabled: boolean }[]) => rows.filter((r) => r.enabled).length;

export interface RequestEditorProps {
  readonly scope: ApiScope;
  readonly path: string;
  readonly paneId: string;
  readonly onUnsavedChange: (unsaved: boolean) => void;
}

export function RequestEditor({ scope, path, paneId, onUnsavedChange }: RequestEditorProps) {
  const doc = useRequestDoc(scope, path);
  const environments = useApiEnvironments(scope.workspaceId, scope.rootName);
  const active = useActiveEnvironment(scope.workspaceId);
  const actions = useOptionalSlotActions();
  const picker = useWorkspacePick(scope);
  const [tab, setTab] = useState<TabId>("params");
  const draft = doc.draft;
  const activeName = active.data ?? "";
  const environment = environments.data?.environments.find((e) => e.name === activeName);
  const collection = useApiCollections(scope.workspaceId, scope.rootName);
  const chain = useMemo(() => folderChain(collection.data?.folders ?? [], path), [collection.data, path]);
  const index = useMemo(() => indexOf(environment, draft?.ownVariables, chain), [environment, draft?.ownVariables, chain]);
  const variables = useMemo<TemplateVariables>(() => ({ describe: (name) => describeVariable(index, name) }), [index]);
  const flow = useSendFlow({ scope, path, draft, dirty: doc.dirty, environmentName: activeName, index, chain });
  const { save } = doc;
  const fileName = path.split("/").pop() ?? path;

  useEffect(() => {
    onUnsavedChange(doc.dirty);
  }, [doc.dirty, onUnsavedChange]);
  useEffect(() => () => onUnsavedChange(false), [onUnsavedChange]);

  // The frame asks before a slot closes or the window quits, and can save what is open.
  useEffect(() => {
    const unregister = registerUnsaved(paneId, { names: () => (doc.dirty ? [fileName] : []), has: (p) => doc.dirty && p === path, saveAll: save });
    notifyUnsaved();
    return unregister;
  }, [paneId, doc.dirty, fileName, path, save]);

  useSlotShortcut("mod+Enter", () => flow.send(), { inTextInput: true });
  useSlotShortcut("Escape", () => flow.running && flow.cancel(), { inTextInput: true });
  useSlotShortcut("mod+s", () => void save(), { inTextInput: true });

  if (draft === null) {
    return doc.status === "failed" ? (
      <div className="p-lg">
        <Banner
          kind="danger"
          message={doc.loadFailure ? apiFailureText(doc.loadFailure) : "This request could not be read."}
          actionLabel="Retry"
          onAction={doc.retryLoad}
        />
      </div>
    ) : (
      <div className="flex flex-1 items-center justify-center p-xl">
        <Spinner size="md" label="Reading the request" />
      </div>
    );
  }

  const set = (patch: Partial<ApiRequestDraftVM>) => doc.edit((d) => ({ ...d, ...patch }));
  const notice =
    flow.failure && flow.failure.kind !== "canceled"
      ? noticeFor(flow.failure, draft, index, chain)
      : flow.run.failure?.kind === "canceled"
        ? noticeFor(flow.run.failure, draft, index, chain)
        : null;
  const fix = (kind: NoticeFix) => {
    if (kind === "approve") flow.reviewApproval();
    else if (kind === "environment") apiViewStore.getState().select({ kind: "environments" });
    else if (kind === "vault")
      (actions?.openBeside ?? actions?.openInNewSlot)?.({
        kind: "vault",
        title: "Vault & Secrets",
        ...(scope.workspaceId ? { workspaceId: scope.workspaceId } : {}),
      });
  };

  return (
    <div data-part="api-request" data-testid="api-workbench" className="flex min-h-0 min-w-0 flex-1 flex-col gap-md overflow-y-auto px-4 py-md">
      {doc.conflict ? (
        <Banner
          kind="warning"
          title="Changed on disk"
          message={
            doc.conflict.keptMine
              ? "You kept your version. Saving will replace what is on disk."
              : doc.conflict.again
                ? "The file changed on disk again after you chose Keep mine. Your edits are still here."
                : "This file was changed outside the editor. Your edits are still here."
          }
          actions={
            <>
              <Button size="sm" variant="secondary" onClick={() => void doc.reload()}>
                Reload
              </Button>
              {doc.conflict.keptMine ? (
                <Button size="sm" variant="danger" busy={doc.saving} onClick={() => void save()}>
                  Overwrite
                </Button>
              ) : (
                <Button size="sm" variant="secondary" onClick={() => void doc.keepMine()}>
                  Keep mine
                </Button>
              )}
            </>
          }
        />
      ) : null}
      {doc.loadFailure && doc.status === "failed" ? (
        <div role="alert">
          <Banner kind="danger" title="Not reloaded" message={apiFailureText(doc.loadFailure)} actionLabel="Retry" onAction={doc.retryLoad} />
        </div>
      ) : null}
      {doc.saveFailure ? <Banner kind="danger" title="Not saved" message={apiFailureText(doc.saveFailure)} /> : null}
      {draft.verifyTls ? null : (
        <div data-part="api-tls-banner">
          <Banner
            kind="danger"
            title="TLS verification is off"
            message="This request accepts any certificate, so anyone on the path can read or change what it sends. Turn it back on in Settings."
          />
        </div>
      )}
      <UrlBar
        method={draft.method}
        url={draft.url}
        onMethod={(method) => set({ method })}
        onUrl={(url) => set({ url })}
        variables={variables}
        running={flow.running}
        onSend={flow.send}
        onCancel={flow.cancel}
      />
      {notice ? <SendNoticeView notice={notice} onFix={fix} /> : null}
      <div className="flex items-center justify-between gap-sm">
        <span data-part="api-dirty" role="status" className="text-caption text-fg-muted">
          {doc.dirty ? "Unsaved changes" : "Saved"}
        </span>
        <Button
          size="sm"
          variant="secondary"
          disabled={!doc.dirty}
          busy={doc.saving}
          icon={<Save className={ICON} strokeWidth={1.5} aria-hidden />}
          onClick={() => void save()}
        >
          Save
        </Button>
      </div>
      <ShadcnTabs value={tab} onValueChange={(next) => setTab(next as TabId)} className="min-h-0 shrink-0 gap-md">
        <ShadcnTabsList aria-label="Request parts">
          <ShadcnTabsTrigger value="params" className="flex-none px-3">
            Params{countOn(draft.query) > 0 ? ` (${countOn(draft.query)})` : ""}
          </ShadcnTabsTrigger>
          <ShadcnTabsTrigger value="headers" className="flex-none px-3">
            Headers{countOn(draft.headers) > 0 ? ` (${countOn(draft.headers)})` : ""}
          </ShadcnTabsTrigger>
          <ShadcnTabsTrigger value="auth" className="flex-none px-3">
            Auth
          </ShadcnTabsTrigger>
          <ShadcnTabsTrigger value="body" className="flex-none px-3">
            Body
          </ShadcnTabsTrigger>
          <ShadcnTabsTrigger value="settings" className="flex-none px-3">
            Settings
          </ShadcnTabsTrigger>
        </ShadcnTabsList>
        <ShadcnTabsContent value="params">
          <KeyValueTable rows={draft.query} onChange={(query) => set({ query })} noun="Query parameter" />
        </ShadcnTabsContent>
        <ShadcnTabsContent value="headers">
          <KeyValueTable rows={draft.headers} onChange={(headers) => set({ headers })} noun="Header" />
        </ShadcnTabsContent>
        <ShadcnTabsContent value="auth">
          <AuthTab auth={draft.auth} onChange={(auth) => set({ auth })} index={index} />
        </ShadcnTabsContent>
        <ShadcnTabsContent value="body">
          <BodyTab
            body={draft.body}
            onChange={(body) => set({ body })}
            variables={variables}
            pick={picker.pick}
            onSend={flow.send}
            onSave={() => void save()}
          />
          {picker.refusal === "" ? null : (
            <p role="alert" className="m-0 pt-sm text-small text-status-danger">
              {picker.refusal}
            </p>
          )}
        </ShadcnTabsContent>
        <ShadcnTabsContent value="settings">
          <SettingsTab timeoutSeconds={draft.timeoutSeconds} followRedirects={draft.followRedirects} verifyTls={draft.verifyTls} onChange={set} />
        </ShadcnTabsContent>
      </ShadcnTabs>
      <ResponsePlaceholder run={flow.run} />
      {flow.run.phase === "needs_confirmation" && flow.run.prompt ? (
        <WarnDialog prompt={flow.run.prompt} onConfirm={flow.confirmWarning} onCancel={flow.dismissWarning} />
      ) : null}
      {flow.approval ? (
        <ApprovalDialog request={flow.approval} busy={flow.approving} onApprove={() => void flow.approve()} onCancel={flow.dismissApproval} />
      ) : null}
    </div>
  );
}
