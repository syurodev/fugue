// One table of the workbench (FUG-292): the header (connection, its label colour, the table) and the tabs Data, Columns, Indexes, Foreign keys and
// DDL. The Data tab keeps its session and its rows while another tab is shown, so a look at the DDL does not reload the table.

import { MessageSquare, RefreshCw, X } from "lucide-react";
import { useState } from "react";
import {
  Badge,
  Banner,
  Button,
  IconButton,
  ServerText,
  ShadcnTabs,
  ShadcnTabsContent,
  ShadcnTabsList,
  ShadcnTabsTrigger,
  Spinner,
  Tooltip,
} from "../../../../kit";
import { type DbConnectionVM, dbFailureText, useTableDescription } from "../../../data";
import { dotClass, envBadge } from "../model/databaseLabels";
import { databaseViewStore } from "../viewStore";
import { DataTab } from "./DataTab";
import { ColumnsTab, DdlTab, ForeignKeysTab, IndexesTab } from "./StructureTabs";
import type { TableTab } from "./tabs";
import { useTableData } from "./useTableData";

type PartId = "data" | "columns" | "indexes" | "foreign-keys" | "ddl";

const PARTS: readonly { readonly id: PartId; readonly label: string }[] = [
  { id: "data", label: "Data" },
  { id: "columns", label: "Columns" },
  { id: "indexes", label: "Indexes" },
  { id: "foreign-keys", label: "Foreign keys" },
  { id: "ddl", label: "DDL" },
];

export function TableWorkbench({ tab, conn }: { readonly tab: TableTab; readonly conn: DbConnectionVM | undefined }) {
  const [part, setPart] = useState<PartId>("data");
  const target = { connectionId: tab.connectionId, workspaceId: tab.workspaceId, database: tab.database, schema: tab.schema, table: tab.table };
  const description = useTableDescription(target);
  const data = useTableData(tab, description.data);
  const badge = conn ? envBadge(conn.envLabel) : null;
  const paint = conn ? dotClass(conn.color) : undefined;
  const openOther = (schema: string, table: string, display: string) =>
    databaseViewStore.getState().openTable({
      connectionId: tab.connectionId,
      workspaceId: tab.workspaceId,
      database: tab.database,
      schema,
      table,
      schemaDisplay: display.slice(0, display.indexOf(".")),
      tableDisplay: display.slice(display.indexOf(".") + 1),
      fkJump: null,
      kind: "table",
    });

  return (
    <div className="flex min-h-0 min-w-0 flex-1 flex-col" data-part="workbench" data-table={tab.tableDisplay}>
      <header className="flex items-center gap-sm border-b border-border-subtle px-md py-sm" data-part="workbench-header">
        <span aria-hidden data-part="db-color-dot" className={`size-2.5 shrink-0 rounded-full ${paint ?? "border border-border-subtle"}`} />
        <div className="flex min-w-0 flex-1 flex-col">
          <h2 className="m-0 flex min-w-0 items-center gap-sm text-body font-semibold text-fg">
            <span className="min-w-0 truncate">
              <ServerText text={tab.schemaDisplay} className="text-fg-muted" />
              <span className="text-fg-subtle">.</span>
              <ServerText text={tab.tableDisplay} />
            </span>
            {description.data && description.data.kind !== "table" ? <Badge code>{description.data.kind.replace("_", " ")}</Badge> : null}
          </h2>
          <span className="flex min-w-0 items-center gap-sm text-caption text-fg-muted">
            <span className="truncate" data-part="workbench-connection">
              {conn?.name ?? "Connection"}
            </span>
            {badge && conn ? (
              <span data-part="db-env">
                <Badge {...badge}>{conn.envLabel}</Badge>
              </span>
            ) : null}
          </span>
        </div>
        <Tooltip content="Coming soon" side="bottom">
          <span className="inline-flex">
            <Button size="sm" variant="bordered" disabled icon={<MessageSquare className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}>
              Chat with agent
            </Button>
          </span>
        </Tooltip>
        <Tooltip content="Reload the table" side="bottom">
          <IconButton
            size="sm"
            variant="ghost"
            label="Reload the table"
            disabled={data.phase !== "ready"}
            onClick={() => {
              description.refetch();
              data.reload();
            }}
            icon={<RefreshCw className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
          />
        </Tooltip>
        <Tooltip content="Close this table" side="bottom">
          <IconButton
            size="sm"
            variant="ghost"
            label="Close this table"
            onClick={() => databaseViewStore.getState().closeTab(tab.id)}
            icon={<X className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
          />
        </Tooltip>
      </header>
      <ShadcnTabs value={part} onValueChange={(v) => setPart(v as PartId)} className="min-h-0 min-w-0 flex-1 gap-0">
        <div className="shrink-0 px-md py-sm">
          <ShadcnTabsList aria-label="Table views">
            {PARTS.map((p) => (
              <ShadcnTabsTrigger key={p.id} value={p.id} className="flex-none px-3">
                {p.label}
              </ShadcnTabsTrigger>
            ))}
          </ShadcnTabsList>
        </div>
        <ShadcnTabsContent value="data" keepMounted className="flex min-h-0 min-w-0 flex-1 flex-col data-[hidden]:hidden">
          <DataTab tab={tab} conn={conn} description={description.data} data={data} />
        </ShadcnTabsContent>
        {(["columns", "indexes", "foreign-keys"] as const).map((id) => (
          <ShadcnTabsContent key={id} value={id} className="flex min-h-0 min-w-0 flex-1 flex-col">
            <Structure id={id} description={description} onOpen={openOther} />
          </ShadcnTabsContent>
        ))}
        <ShadcnTabsContent value="ddl" className="flex min-h-0 min-w-0 flex-1 flex-col">
          {part === "ddl" ? <DdlTab target={target} active /> : null}
        </ShadcnTabsContent>
      </ShadcnTabs>
    </div>
  );
}

function Structure({
  id,
  description,
  onOpen,
}: {
  readonly id: "columns" | "indexes" | "foreign-keys";
  readonly description: ReturnType<typeof useTableDescription>;
  readonly onOpen: (schema: string, table: string, display: string) => void;
}) {
  if (description.isLoading) {
    return (
      <div className="flex items-center gap-sm p-lg text-small text-fg-muted" role="status">
        <Spinner size="sm" label="Reading the structure" /> Reading the structure…
      </div>
    );
  }
  if (description.error || !description.data) {
    return (
      <div className="flex flex-col items-start gap-sm p-lg">
        <Banner
          kind="danger"
          message={description.error ? dbFailureText(description.error) : "The structure could not be read."}
          actionLabel="Retry"
          onAction={description.refetch}
        />
      </div>
    );
  }
  if (id === "columns") return <ColumnsTab table={description.data} />;
  if (id === "indexes") return <IndexesTab table={description.data} />;
  return <ForeignKeysTab table={description.data} onOpen={onOpen} />;
}
