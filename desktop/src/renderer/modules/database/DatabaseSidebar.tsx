// The sidebar the frame shows while the Database section is active (FUG-291, database.mdx §8): connections grouped by scope,
// and under each one the databases, schemas, object groups and objects, read one level at a time as the nodes are opened.
// Selecting a connection opens its form in the Database slot; the context menu offers Refresh, Duplicate, Edit, Delete and
// Copy name. This file owns the data; the rows are in DbTreeRowView.

import { Database, Plus } from "lucide-react";
import { useCallback, useMemo, useRef, useState } from "react";
import { Button, IconButton, SidebarShell, Tooltip, VirtualList } from "../../../kit";
import { classifyDbError, type DbConnectionVM, dbFailureText, useDbCall, useDbConnections, useRetryCatalog, useWorkspaces } from "../../data";
import { DeleteConnectionDialog, ProvidePasswordDialog } from "./DbDialogs";
import { type DbRowActions, DbTreeRowView } from "./DbTreeRowView";
import { useEngines } from "./engines";
import { openExport } from "./export";
import { ariaPositions, buildRows, type DbTreeRow, groupConnections, rememberDefaultNames } from "./model/databaseTree";
import { useNewSqlFile } from "./sqlfile/useNewSqlFile";
import { useCatalogLoads } from "./useCatalogLoads";
import { useDbTreeNav } from "./useDbTreeNav";
import { databaseViewStore, useDatabaseView } from "./viewStore";

const ROW_HEIGHT = 28;
const estimateRow = () => ROW_HEIGHT;
const rowKey = (row: DbTreeRow) => row.key;
const NO_ROWS: readonly DbTreeRow[] = [];

export function DatabaseSidebar() {
  const stored = useDatabaseView((s) => s.workspaceId);
  const expanded = useDatabaseView((s) => s.expanded);
  const selection = useDatabaseView((s) => s.selection);
  const workspaces = useWorkspaces();
  const workspaceId = stored !== "" ? stored : (workspaces.data?.[0]?.id ?? "");
  const workspaceName = workspaces.data?.find((w) => w.id === workspaceId)?.name ?? "";
  const list = useDbConnections(workspaceId);
  const retryCatalog = useRetryCatalog();
  const withheld = list.data?.detailsWithheld ?? false;
  const groups = useMemo(() => groupConnections(list.data?.connections ?? [], workspaceName), [list.data, workspaceName]);
  const loads = useCatalogLoads(groups, expanded, withheld, workspaceId);
  const engines = useEngines();
  const remembered = useRef(new Map<string, { readonly rev: number; readonly name: string }>());
  const defaultNames = useMemo(() => {
    remembered.current = rememberDefaultNames(remembered.current, groups, loads);
    return new Map([...remembered.current].map(([id, v]) => [id, v.name]));
  }, [loads, groups]);
  const rows = useMemo(
    () => (list.data ? buildRows({ groups, expanded, loads, withheld, engines, defaultNames }) : NO_ROWS),
    [list.data, groups, expanded, loads, withheld, engines, defaultNames],
  );
  const positions = useMemo(() => ariaPositions(rows), [rows]);
  const byId = useMemo(() => new Map(groups.flatMap((g) => g.connections).map((c) => [c.id, c])), [groups]);

  const [deleting, setDeleting] = useState<DbConnectionVM | null>(null);
  const [asking, setAsking] = useState<DbConnectionVM | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const duplicate = useDbCall((actions, c: DbConnectionVM) => actions.duplicate(c.id, workspaceId));
  const refresh = useDbCall((actions, a: { readonly conn: DbConnectionVM; readonly database: string; readonly schema: string }) =>
    actions.refreshSchema(a.conn.id, workspaceId, a.database, a.schema),
  );

  const newSqlFile = useNewSqlFile(workspaceId);
  const state = databaseViewStore.getState();
  const edit = useCallback((conn: DbConnectionVM) => databaseViewStore.getState().select({ kind: "connection", id: conn.id }), []);
  const openObject = useCallback(
    (row: Extract<DbTreeRow, { kind: "object" }>) => {
      // A sequence, function or procedure has no rows to show.
      if (row.object.kind !== "table" && row.object.kind !== "view" && row.object.kind !== "materialized_view") return;
      databaseViewStore.getState().openTable({
        connectionId: row.conn.id,
        workspaceId,
        database: row.database,
        schema: row.schema.name,
        table: row.object.name.name,
        schemaDisplay: row.schema.display,
        tableDisplay: row.object.name.display,
        fkJump: null,
        kind: row.object.kind,
      });
    },
    [workspaceId],
  );
  const activate = useCallback(
    (row: DbTreeRow) => {
      if (row.kind === "connection") {
        // Enter opens the form and the node; only the triangle and Left close it.
        edit(row.conn);
        if (row.expandable && !row.expanded) state.open(row.key);
      } else if (row.kind === "object") openObject(row);
      else if (row.kind !== "status" && row.kind !== "group") state.toggle(row.key);
    },
    [edit, state, openObject],
  );
  const nav = useDbTreeNav(rows, activate);

  const actions: DbRowActions = useMemo(
    () => ({
      toggle: (row) => databaseViewStore.getState().toggle(row.key),
      edit,
      refresh: (conn, database, schema) => {
        setNotice(null);
        refresh.run({ conn, database, schema }).catch((e: unknown) => setNotice(dbFailureText(classifyDbError(e))));
      },
      duplicate: (conn) => {
        setNotice(null);
        duplicate
          .run(conn)
          .then((copy) => databaseViewStore.getState().select({ kind: "connection", id: copy.id }))
          .catch((e: unknown) => setNotice(dbFailureText(classifyDbError(e))));
      },
      remove: setDeleting,
      newSqlFile: (conn, choose) => {
        setNotice(null);
        void newSqlFile(conn, choose).then(setNotice);
      },
      exportObject: (conn, schema, table) =>
        openExport({ workspaceId, name: table, engine: conn.engine, source: { kind: "table", connectionId: conn.id }, schema, table }),
      openObject,
      copyName: (name) => void navigator.clipboard?.writeText(name).catch(() => undefined),
      retry: (key) => retryCatalog(key.split(":")[1] ?? ""),
      askPassword: setAsking,
      connectionOf: (id) => byId.get(id),
      onKeyDown: nav.onKeyDown,
      selectedId: selection?.kind === "connection" ? selection.id : undefined,
      positions,
    }),
    [positions, edit, refresh, duplicate, retryCatalog, byId, nav.onKeyDown, selection, workspaceId, openObject, newSqlFile],
  );

  return (
    <SidebarShell
      ariaLabel="Database connections"
      scroll="virtual"
      header={
        <>
          <span className="text-small font-medium text-fg select-none">Database</span>
          <Tooltip content="New connection" side="bottom">
            <IconButton
              size="xs"
              variant="ghost"
              label="New connection"
              onClick={() => databaseViewStore.getState().newConnection()}
              icon={<Plus className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
            />
          </Tooltip>
        </>
      }
      toolbar={
        notice ? (
          <p role="alert" className="m-0 text-caption text-status-danger">
            {notice}
          </p>
        ) : undefined
      }
    >
      <div ref={nav.rootRef} className="flex min-h-0 flex-1 flex-col">
        {list.isLoading ? (
          <p className="px-3 py-4 text-small text-fg-muted">Loading connections…</p>
        ) : list.error ? (
          <div className="flex flex-col items-start gap-sm px-3 py-4">
            <p className="m-0 text-small text-status-danger">{dbFailureText(list.error)}</p>
            <Button size="xs" variant="bordered" onClick={list.refetch}>
              Retry
            </Button>
          </div>
        ) : rows.length === 0 ? (
          <div data-testid="db-sidebar-empty" className="flex flex-col items-start gap-md px-3 py-4">
            <Database className="size-[var(--icon-md)] text-icon-muted" strokeWidth={1.5} aria-hidden />
            <p className="m-0 text-small text-fg-muted">No connections yet. A connection holds a server, a user and how to reach it.</p>
            <Button
              size="sm"
              variant="primary"
              icon={<Plus className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
              onClick={() => databaseViewStore.getState().newConnection()}
            >
              New connection
            </Button>
          </div>
        ) : (
          <VirtualList
            role="tree"
            ariaLabel="Database connections"
            items={rows}
            layout="full"
            gapClassName=""
            innerClassName="px-1 py-1"
            getItemKey={rowKey}
            estimateSize={estimateRow}
            anchorRequest={nav.anchor}
            renderItem={(row) => <DbTreeRowView row={row} focused={row.key === nav.focusKey} actions={actions} />}
          />
        )}
      </div>
      {deleting ? (
        <DeleteConnectionDialog
          conn={deleting}
          workspaceId={workspaceId}
          onClose={() => setDeleting(null)}
          onDeleted={() => {
            const s = databaseViewStore.getState();
            s.closeConnection(deleting.id);
            if (s.selection?.kind === "connection" && s.selection.id === deleting.id) s.select(null);
            setDeleting(null);
          }}
        />
      ) : null}
      {asking ? <ProvidePasswordDialog conn={asking} workspaceId={workspaceId} onClose={() => setAsking(null)} /> : null}
    </SidebarShell>
  );
}
