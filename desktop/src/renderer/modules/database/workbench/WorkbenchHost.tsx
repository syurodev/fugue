// The slot's table workbench (FUG-292): the open tables as tabs, each with its own session. Every tab stays mounted while another is
// shown, so a table keeps its rows, its filter and its scroll; a tab closes from its header.

import { DocumentTabs, ShadcnTabs, ShadcnTabsContent } from "../../../../kit";
import { useDbConnections } from "../../../data";
import { KIND_ICON } from "../DbTreeRowView";
import { databaseViewStore, useDatabaseView } from "../viewStore";
import { TableWorkbench } from "./TableWorkbench";
import type { TableTab } from "./tabs";

function TableIcon({ kind = "table" }: { readonly kind?: TableTab["kind"] }) {
  const Icon = KIND_ICON[kind];
  return <Icon className="size-[var(--icon-xs)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />;
}

export function WorkbenchHost({ workspaceId }: { readonly workspaceId: string }) {
  const { tabs, activeId } = useDatabaseView((s) => s.workbench);
  const list = useDbConnections(workspaceId);
  const byId = new Map((list.data?.connections ?? []).map((c) => [c.id, c]));
  if (tabs.length === 0) return <p className="m-0 p-lg text-small text-fg-muted">Open a table from the tree.</p>;
  return (
    <ShadcnTabs
      value={activeId ?? tabs[0]?.id ?? ""}
      onValueChange={(v) => databaseViewStore.getState().activateTab(String(v))}
      className="min-h-0 min-w-0 flex-1 gap-0"
      data-part="workbench-host"
    >
      <div className="shrink-0 px-sm pt-sm">
        <DocumentTabs
          aria-label="Open tables"
          tabPart="table-tab"
          value={activeId ?? tabs[0]?.id ?? ""}
          onValueChange={(id) => databaseViewStore.getState().activateTab(id)}
          onClose={(id) => databaseViewStore.getState().closeTab(id)}
          tabs={tabs.map((t) => ({
            id: t.id,
            label: t.tableDisplay,
            icon: <TableIcon kind={t.kind} />,
            badge: t.fkJump ? <span className="text-caption text-fg-subtle">key</span> : null,
          }))}
        />
      </div>
      {tabs.map((t) => (
        <ShadcnTabsContent key={t.id} value={t.id} keepMounted className="flex min-h-0 min-w-0 flex-1 flex-col data-[hidden]:hidden">
          <TableWorkbench tab={t} conn={byId.get(t.connectionId)} />
        </ShadcnTabsContent>
      ))}
    </ShadcnTabs>
  );
}
