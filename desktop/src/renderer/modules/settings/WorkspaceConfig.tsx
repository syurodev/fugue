// The workspace half of the settings screen: pick a workspace, then its
// effective config (read only) or its raw config (editable), and the card for a
// policy change that waits for the owner. The vault and its secrets are a
// separate screen and never appear here.

import { useState } from "react";
import { Banner, PanelCard, Select, Spinner, Tabs, TabsList, TabsPanel, TabsTab } from "../../../kit";
import { useWorkspaceDetail, useWorkspaces } from "../../data";
import { EffectiveConfigView } from "./EffectiveConfigView";
import { PolicyConfirmCard } from "./PolicyConfirmCard";
import { RawTomlEditor } from "./RawTomlEditor";
import { resolveWorkspaceId } from "./settingsModel";

export function WorkspaceConfig({ initialWorkspaceId }: { readonly initialWorkspaceId?: string }) {
  const workspaces = useWorkspaces();
  const [chosen, setChosen] = useState<string | null>(initialWorkspaceId ?? null);
  const list = workspaces.data ?? [];
  const workspaceId = resolveWorkspaceId(chosen, list);
  const detail = useWorkspaceDetail(workspaceId);
  // A reload remounts the editors from the freshly read detail.
  const [generation, setGeneration] = useState(0);
  const { refetch } = detail;
  const reload = async () => {
    await refetch();
    setGeneration((g) => g + 1);
  };

  return (
    <PanelCard title="Workspace configuration" description="The settings of one workspace, kept in its fugue.toml.">
      <div className="flex flex-col gap-md" data-part="workspace-config">
        {workspaces.isLoading ? (
          <Spinner />
        ) : list.length === 0 ? (
          <p className="m-0 text-small text-fg-muted">No workspaces yet. Create one from the sidebar.</p>
        ) : (
          <>
            <Select
              label="Workspace"
              value={workspaceId}
              options={list.map((w) => ({ value: w.id, label: w.name }))}
              onValueChange={(next) => setChosen(next)}
            />
            {detail.isLoading ? (
              <Spinner />
            ) : detail.error || !detail.data ? (
              <Banner kind="danger" message="Could not read this workspace." actionLabel="Retry" onAction={() => void refetch()} />
            ) : (
              <>
                {detail.data.configError ? (
                  <Banner
                    kind="warning"
                    message={`The stored configuration does not load${detail.data.configError.key ? ` (${detail.data.configError.key}, line ${detail.data.configError.line})` : ""}. Fix it in the raw editor.`}
                  />
                ) : null}
                {detail.data.pendingPolicyConfirmation ? <PolicyConfirmCard detail={detail.data} onStale={() => void reload()} /> : null}
                <Tabs defaultValue="effective" variant="mode">
                  <TabsList>
                    <TabsTab value="effective">Effective</TabsTab>
                    <TabsTab value="raw">Raw TOML</TabsTab>
                  </TabsList>
                  <TabsPanel value="effective" className="pt-md">
                    <EffectiveConfigView workspaceId={workspaceId} />
                  </TabsPanel>
                  <TabsPanel value="raw" className="pt-md">
                    <RawTomlEditor key={`${workspaceId}:${generation}`} detail={detail.data} onReload={reload} />
                  </TabsPanel>
                </Tabs>
              </>
            )}
          </>
        )}
      </div>
    </PanelCard>
  );
}
