// The slot's table workbench (FUG-292): the open tables as tabs, each with its own session. Every tab stays mounted while another is
// shown, so a table keeps its rows, its filter and its scroll; a tab closes from its header.

import { DocumentTabs } from "../../../../kit";
import { useDbConnections } from "../../../data";
import { TableIcon } from "../objectKindIcon";
import { databaseViewStore, useDatabaseView } from "../viewStore";
import { TableWorkbench } from "./TableWorkbench";

export function WorkbenchHost({ workspaceId }: { readonly workspaceId: string }) {
  const { tabs, activeId } = useDatabaseView((s) => s.workbench);
  const list = useDbConnections(workspaceId);
  const byId = new Map((list.data?.connections ?? []).map((c) => [c.id, c]));
  if (tabs.length === 0) return <p className="m-0 p-lg text-small text-fg-muted">Open a table from the tree.</p>;
  const byTab = new Map(tabs.map((t) => [t.id, t]));
  return (
    <DocumentTabs
      aria-label="Open tables"
      part="workbench-host"
      tabPart="table-tab"
      className="min-h-0 flex-1"
      headerClassName="shrink-0 px-sm pt-sm"
      panelClassName="flex min-h-0 min-w-0 flex-1 flex-col data-[hidden]:hidden"
      value={activeId ?? tabs[0]?.id ?? ""}
      onValueChange={(id) => databaseViewStore.getState().activateTab(id)}
      onClose={(id) => databaseViewStore.getState().closeTab(id)}
      tabs={tabs.map((t) => ({
        id: t.id,
        label: t.tableDisplay,
        icon: <TableIcon kind={t.kind} />,
        badge: t.fkJump ? <span className="text-caption text-fg-subtle">key</span> : null,
      }))}
      renderPanel={(t) => {
        const tab = byTab.get(t.id);
        return tab ? <TableWorkbench tab={tab} conn={byId.get(tab.connectionId)} /> : null;
      }}
    />
  );
}
