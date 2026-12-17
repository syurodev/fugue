// The API client slot (FUG-351, FUG-352): the request editor of the request the sidebar selected, the environment editor, or, when there is
// nothing to show, the states of the collection (loading, error with retry, "No requests yet"). The tree and the environment bar are
// in the sidebar. The editor asks before it leaves changes behind.

import { Globe, Plus } from "lucide-react";
import { useEffect, useState } from "react";
import { Banner, Button, Dialog, SlotContainer } from "../../../kit";
import { apiFailureText, useApiCollections } from "../../data";
import { type SlotProps, useSlotChrome } from "../../slot";
import { EnvironmentEditor } from "./EnvironmentEditor";
import { ImportMenu } from "./ImportMenu";
import { ROOT_FOLDER } from "./model/tree";
import { RequestEditor } from "./request/RequestEditor";
import { useApiScope } from "./useApiScope";
import { useTreeActions } from "./useTreeActions";
import { type ApiSelection, apiViewStore, useApiView } from "./viewStore";
import { ImportPlaceholder } from "./WorkbenchPlaceholder";

const ICON = "size-[var(--icon-sm)]";

const sameSelection = (a: ApiSelection | null, b: ApiSelection | null): boolean =>
  a === b || (a !== null && b !== null && a.kind === b.kind && (a.kind !== "request" || a.path === (b as typeof a).path));

/** One screen per workspace: opening another workspace's collection in the same slot starts clean. */
export function ApiSlot({ pane }: SlotProps) {
  return <ApiView key={pane.workspaceId ?? ""} pane={pane} workspaceId={pane.workspaceId ?? ""} />;
}

function ApiView({ pane, workspaceId }: { readonly pane: SlotProps["pane"]; readonly workspaceId: string }) {
  const chrome = useSlotChrome();
  const wanted = useApiView((s) => s.selection);
  const scope = useApiScope();
  const list = useApiCollections(scope.workspaceId, scope.rootName);
  const tree = useTreeActions(scope, list.data);
  // What the slot shows follows the sidebar's selection, except while the editor holds changes that are not saved.
  const [shown, setShown] = useState<ApiSelection | null>(wanted);
  const [unsaved, setUnsaved] = useState(false);
  const asking = !sameSelection(wanted, shown) && unsaved;

  useEffect(() => {
    if (workspaceId !== "") apiViewStore.getState().setWorkspace(workspaceId);
  }, [workspaceId]);

  useEffect(() => {
    if (!unsaved && !sameSelection(wanted, shown)) setShown(wanted);
  }, [wanted, shown, unsaved]);

  const request = shown?.kind === "request" ? list.data?.requests.find((r) => r.path === shown.path) : undefined;
  const editing = shown?.kind === "environments";
  // A request that was deleted or moved away by someone else leaves nothing to open.
  const nothing = list.data !== undefined && list.data.requests.length === 0 && shown === null;
  const noRoot = scope.noRoot;

  return (
    <>
      <SlotContainer
        chrome={chrome}
        layout={request ? "flush" : "full"}
        scroll={request ? "virtual" : "auto"}
        loading={!editing && (scope.isLoading || list.isLoading)}
        error={!editing && list.error ? apiFailureText(list.error) : null}
        onRetry={list.refetch}
        empty={!editing && (nothing || noRoot)}
        emptyProps={
          noRoot
            ? {
                icon: <Globe className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
                title: "No folder to keep requests in",
                description: "A collection is files under .fugue/api/ in a workspace folder Fugue may write to. This workspace has none.",
              }
            : {
                testId: "api-empty",
                icon: <Globe className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
                title: "No requests yet",
                description: "A request is a file in .fugue/api/ of your workspace, so it lives in git with the rest of the project.",
                action: (
                  <>
                    <Button
                      size="sm"
                      variant="primary"
                      busy={tree.busy}
                      icon={<Plus className={ICON} strokeWidth={1.5} aria-hidden />}
                      onClick={() => tree.createRequest(ROOT_FOLDER)}
                    >
                      New request
                    </Button>
                    <ImportMenu
                      trigger={
                        <Button size="sm" variant="bordered">
                          Import
                        </Button>
                      }
                    />
                  </>
                ),
              }
        }
        banner={tree.notice ? <Banner kind="danger" message={tree.notice} dismissible onDismiss={tree.clearNotice} /> : undefined}
      >
        {editing ? (
          <EnvironmentEditor scope={scope} onUnsavedChange={setUnsaved} />
        ) : shown?.kind === "import" ? (
          <ImportPlaceholder />
        ) : request ? (
          <RequestEditor key={request.path} scope={scope} path={request.path} paneId={pane.id} onUnsavedChange={setUnsaved} />
        ) : (
          <p className="m-0 flex flex-1 items-center justify-center p-xl text-small text-fg-muted">Select a request, or create one.</p>
        )}
      </SlotContainer>
      {asking ? (
        <Dialog
          open
          onOpenChange={(open) => {
            if (!open) apiViewStore.getState().select(shown);
          }}
          variant="confirm"
          title="Discard your changes?"
          description={`${editing ? "This environment" : "This request"} has changes that are not saved. Leaving it throws them away.`}
          primaryLabel="Discard changes"
          cancelLabel="Keep editing"
          onPrimary={() => {
            setUnsaved(false);
            setShown(wanted);
          }}
          onCancel={() => apiViewStore.getState().select(shown)}
        />
      ) : null}
    </>
  );
}
