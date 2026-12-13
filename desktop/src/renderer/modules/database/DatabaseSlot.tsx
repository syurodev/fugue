// The Database slot (FUG-291): the connection form for the connection the sidebar's tree selected, or a new one. The sidebar
// (DatabaseSidebar) owns the tree and the selection through the module's view store; this file shows the form, and asks before the
// form's unsaved changes are thrown away by selecting another connection.

import { Database, Plus } from "lucide-react";
import { type ComponentType, useCallback, useEffect, useState } from "react";
import { Banner, Button, Dialog, SlotContainer } from "../../../kit";
import { AgentBanner, AgentDiff, AgentReplaceCard, useAgentRequests } from "../../agentui";
import { type DbConnectionVM, dbFailureText, useDbConnections, useSshConfigs, useWorkspaces } from "../../data";
import { type SlotProps, useSlotActions, useSlotChrome } from "../../slot";
import { DatabaseEditor } from "./DatabaseEditor";
import { previewDbDraft } from "./dbPrefill";
import { useEngines } from "./engines";
import { ExportSheetHost } from "./export";
import { type DbDraft, draftFromConnection, emptyDbDraft } from "./model/databaseModel";
import type { SshPickerProps } from "./SshSslTab";
import { type DatabaseSelection, databaseViewStore, useDatabaseView } from "./viewStore";
import { WorkbenchHost } from "./workbench/WorkbenchHost";

/** The file chooser the preload offers (the one the SSH key file uses); undefined in a browser preview, where the path is typed. */
function pickFileBridge(): (() => Promise<string | null>) | undefined {
  const bridge = typeof window === "undefined" ? undefined : window.fugue;
  return bridge?.pickKeyFile ? () => bridge.pickKeyFile?.("home") ?? Promise.resolve(null) : undefined;
}

const sameSelection = (a: DatabaseSelection | null, b: DatabaseSelection | null) =>
  a === b ||
  (a?.kind === "connection" && b?.kind === "connection" && a.id === b.id) ||
  (a?.kind === "new" && b?.kind === "new" && a.nonce === b.nonce) ||
  (a?.kind === "tables" && b?.kind === "tables");

export interface DatabaseSlotProps extends SlotProps {
  readonly SshPicker: ComponentType<SshPickerProps>;
}

/** One screen per workspace: opening another workspace's connections in the same slot starts clean. */
export function DatabaseSlot({ pane, SshPicker }: DatabaseSlotProps) {
  return <DatabaseView key={pane.workspaceId ?? ""} pane={pane} SshPicker={SshPicker} />;
}

function DatabaseView({ pane, SshPicker }: DatabaseSlotProps) {
  const chrome = useSlotChrome();
  const engines = useEngines();
  const workspaceId = pane.workspaceId ?? "";
  const workspaces = useWorkspaces();
  const workspaceName = workspaces.data?.find((w) => w.id === workspaceId)?.name ?? "";
  const list = useDbConnections(workspaceId);
  const connections = list.data?.connections ?? [];
  const withheld = list.data?.detailsWithheld ?? false;
  const sshList = useSshConfigs(workspaceId);
  const wanted = useDatabaseView((s) => s.selection);
  // What the form shows. It follows the sidebar's selection, except while the form holds changes that are not saved.
  const [shown, setShown] = useState<DatabaseSelection | null>(wanted);
  const [unsaved, setUnsaved] = useState(false);
  const asking = wanted !== null && !sameSelection(wanted, shown) && unsaved;

  useEffect(() => {
    databaseViewStore.getState().setWorkspace(workspaceId);
  }, [workspaceId]);

  // A new `.sql` file made from the tree opens as a File slot beside this one (FUG-293): the tree has no slot of its own.
  const actions = useSlotActions();
  const request = useDatabaseView((s) => s.sqlFileRequest);
  useEffect(() => {
    if (!request || request.workspaceId !== workspaceId) return;
    const pane = {
      kind: "file" as const,
      title: "File",
      workspaceId,
      rootName: request.rootName,
      files: [{ path: request.path, sql: { connectionId: request.connectionId, schema: "" } }],
      activeFile: request.path,
    };
    if (actions.openBeside) actions.openBeside(pane);
    else actions.openInNewSlot(pane);
    databaseViewStore.getState().clearSqlFileRequest(request.nonce);
  }, [request, workspaceId, actions]);

  useEffect(() => {
    if (!sameSelection(wanted, shown) && !unsaved) setShown(wanted);
  }, [wanted, shown, unsaved]);

  const selected: DbConnectionVM | undefined = shown?.kind === "connection" ? connections.find((c) => c.id === shown.id) : undefined;
  // A connection that was deleted elsewhere closes the form instead of showing a stale one.
  useEffect(() => {
    if (shown?.kind === "connection" && list.data && !selected) databaseViewStore.getState().select(null);
  }, [shown, list.data, selected]);

  const seed: DbDraft | null = shown?.kind === "new" ? emptyDbDraft(workspaceId, engines) : selected ? draftFromConnection(selected, engines) : null;
  // Locked, the host sends names only and the form would be blank: the editor starts over when the vault unlocks.
  const baseKey = shown?.kind === "new" ? `new-${shown.nonce}` : (selected?.id ?? "none");

  // An agent's request (FUG-307): a draft meant for a new connection must not land in a saved one the user has not chosen.
  const agent = useAgentRequests({
    screen: "database.connection",
    workspaceId,
    ready: list.data !== undefined && !withheld && sshList.data !== undefined,
    hasItem: (id) => connections.some((c) => c.id === id),
    target: shown?.kind === "new" ? "new" : selected ? "existing" : "none",
    currentId: selected?.id,
    unsaved,
    baseKey,
    openItem: (id) => databaseViewStore.getState().select({ kind: "connection", id }),
    freshNew: () => {
      // The user agreed to replace the form, so no "Discard your changes?" question follows.
      databaseViewStore.getState().newConnection();
      const next = databaseViewStore.getState().selection;
      setUnsaved(false);
      setShown(next);
      return `new-${next?.kind === "new" ? next.nonce : 0}`;
    },
  });
  const editorKey = `${baseKey}:${withheld ? "locked" : "open"}:${agent.application?.request.requestId ?? ""}`;

  // Before the user agrees to replace a saved connection's form, show what the draft would change in it (UIA-15).
  const asked = agent.ask?.currentId === undefined ? undefined : connections.find((c) => c.id === agent.ask?.currentId);
  const preview = agent.ask && asked ? previewDbDraft(asked, agent.ask.request.draft, { engines, sshConfigs: sshList.data?.configs ?? [] }) : undefined;
  const askCard = agent.ask ? (
    <AgentReplaceCard
      sessionLabel={agent.ask.request.sessionLabel}
      reason={agent.ask.reason}
      onReplace={agent.replace}
      onKeep={agent.keep}
      preview={preview ? <AgentDiff changes={preview.changes} clearsSecret={preview.cleared.name !== ""} secretName={preview.cleared.name} /> : undefined}
    />
  ) : undefined;

  const open = useCallback((c: DbConnectionVM) => databaseViewStore.getState().select({ kind: "connection", id: c.id }), []);
  const empty = list.data !== undefined && connections.length === 0 && shown === null;
  const startNew = () => databaseViewStore.getState().newConnection();

  const discard = () => {
    setUnsaved(false);
    setShown(wanted);
  };
  // Keep editing: the sidebar's selection goes back to what the form shows.
  const keep = () => databaseViewStore.getState().select(shown);

  return (
    <>
      <SlotContainer
        chrome={chrome}
        layout="flush"
        scroll="virtual"
        loading={list.isLoading}
        error={list.error ? dbFailureText(list.error) : null}
        onRetry={list.refetch}
        empty={empty}
        emptyProps={{
          testId: "db-empty",
          icon: <Database className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
          title: "No database connections yet",
          description: "A connection holds a server, a user and how to reach it. Use a read-only role for connections an agent may use.",
          action: (
            <Button size="sm" variant="primary" icon={<Plus className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />} onClick={startNew}>
              New connection
            </Button>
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
        <div className="@container flex min-h-0 flex-1" data-testid="db-slot" data-part="db-slot">
          {shown?.kind === "tables" ? (
            <WorkbenchHost workspaceId={workspaceId} />
          ) : seed ? (
            <DatabaseEditor
              key={editorKey}
              seed={seed}
              saved={shown?.kind === "new" ? undefined : selected}
              workspaceId={workspaceId}
              workspaceName={workspaceName}
              withheld={withheld}
              SshPicker={SshPicker}
              pickFile={pickFileBridge()}
              onSaved={open}
              onDuplicated={open}
              onDeleted={() => databaseViewStore.getState().select(null)}
              onUnsavedChange={setUnsaved}
              agent={agent.application ?? undefined}
              agentAsk={askCard}
            />
          ) : (
            <div className="flex flex-1 flex-col items-center justify-center gap-md p-xl">
              <p className="m-0 text-small text-fg-muted">Select a connection in the sidebar, or create one.</p>
              <Button size="sm" variant="bordered" icon={<Plus className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />} onClick={startNew}>
                New connection
              </Button>
            </div>
          )}
        </div>
      </SlotContainer>
      <ExportSheetHost />
      {asking ? (
        <Dialog
          open
          onOpenChange={(isOpen) => {
            if (!isOpen) keep();
          }}
          variant="confirm"
          title="Discard your changes?"
          description="This connection has changes that are not saved. Leaving it throws them away."
          primaryLabel="Discard changes"
          cancelLabel="Keep editing"
          onPrimary={discard}
          onCancel={keep}
        />
      ) : null}
    </>
  );
}
