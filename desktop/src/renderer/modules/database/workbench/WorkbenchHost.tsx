// The slot's table workbench (FUG-292): the open tables as tabs, each with its own session. Every tab stays mounted while another is
// shown, so a table keeps its rows, its filter and its scroll; a tab closes from its header.

import { ServerText, ShadcnTabs, ShadcnTabsContent, ShadcnTabsList, ShadcnTabsTrigger } from "../../../../kit";
import { useDbConnections } from "../../../data";
import { databaseViewStore, useDatabaseView } from "../viewStore";
import { TableWorkbench } from "./TableWorkbench";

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
      <ShadcnTabsList
        variant="line"
        className="w-full justify-start gap-0 overflow-x-auto border-b border-border-subtle bg-surface-base px-sm"
        aria-label="Open tables"
      >
        {tabs.map((t) => (
          <ShadcnTabsTrigger key={t.id} value={t.id} className="max-w-56 flex-none px-3" data-part="table-tab">
            <span className="min-w-0 truncate">
              <ServerText text={t.tableDisplay} />
            </span>
            {t.fkJump ? <span className="text-caption text-fg-subtle">key</span> : null}
          </ShadcnTabsTrigger>
        ))}
      </ShadcnTabsList>
      {tabs.map((t) => (
        <ShadcnTabsContent key={t.id} value={t.id} keepMounted className="flex min-h-0 min-w-0 flex-1 flex-col data-[hidden]:hidden">
          <TableWorkbench tab={t} conn={byId.get(t.connectionId)} />
        </ShadcnTabsContent>
      ))}
    </ShadcnTabs>
  );
}
