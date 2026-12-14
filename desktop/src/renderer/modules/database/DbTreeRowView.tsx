// One row of the Database tree (FUG-291). The row is a tree item: arrows move, Enter opens or closes, Shift+F10 or the menu key
// opens the context menu. Every name the server sent renders through ServerText (plain text, hidden characters made visible).

import {
  ChevronDown,
  ChevronRight,
  Copy,
  Database as DatabaseIcon,
  FileCode,
  FileDown,
  Folder,
  Layers,
  Lock,
  Pencil,
  RefreshCw,
  Sigma,
  Trash2,
  TriangleAlert,
} from "lucide-react";
import type { KeyboardEvent, MouseEvent, ReactNode } from "react";
import {
  Badge,
  Button,
  ContextMenu,
  ContextMenuContent,
  ContextMenuItem,
  ContextMenuSeparator,
  ContextMenuTrigger,
  cn,
  ServerText,
  Spinner,
  Tooltip,
} from "../../../kit";
import { type DbConnectionVM, type DbObjectKindVM, type DbWarningVM, dbFailureText, visibleText } from "../../data";
import { useEngines } from "./engines";
import { dotClass, envBadge } from "./model/databaseLabels";
import { catalogWarningText, type DbTreeRow, FOLDER_LABEL } from "./model/databaseTree";
import { KIND_ICON } from "./objectKindIcon";

export interface DbRowActions {
  readonly toggle: (row: DbTreeRow) => void;
  readonly edit: (conn: DbConnectionVM) => void;
  readonly refresh: (conn: DbConnectionVM, database: string, schema: string) => void;
  readonly duplicate: (conn: DbConnectionVM) => void;
  readonly remove: (conn: DbConnectionVM) => void;
  readonly copyName: (name: string) => void;
  /** Makes a `.sql` file for the connection and opens it (FUG-293); `choose` asks which folder first. */
  readonly newSqlFile: (conn: DbConnectionVM, choose: boolean) => void;
  /** Opens the export sheet for a table or a view (FUG-306). */
  readonly exportObject: (conn: DbConnectionVM, schema: string, table: string) => void;
  /** Opens a table, view or materialized view in the workbench. */
  readonly openObject: (row: Extract<DbTreeRow, { kind: "object" }>) => void;
  readonly retry: (key: string) => void;
  /** Asks for the password of a save mode "never" connection, then reads again. */
  readonly askPassword: (conn: DbConnectionVM) => void;
  readonly connectionOf: (id: string) => DbConnectionVM | undefined;
  readonly onKeyDown: (event: KeyboardEvent<HTMLElement>, row: DbTreeRow) => void;
  readonly selectedId: string | undefined;
  /** Each item's place among its siblings: the list is virtualized, so the screen reader cannot count the rows itself. */
  readonly positions: ReadonlyMap<string, { readonly pos: number; readonly size: number }>;
}

const INDENT_PX = 12;
const ROW_CLASS =
  "kit-focus-ring flex h-7 w-full min-w-0 cursor-pointer items-center gap-1.5 rounded-md pe-2 text-left text-small text-fg transition-colors duration-[var(--duration-snappy)] hover:bg-hover-wash active:bg-pressed-wash";
const ICON = "size-[var(--icon-sm)] shrink-0 text-icon-muted";
const indent = (depth: number) => ({ paddingInlineStart: `${depth * INDENT_PX + 6}px` });

/** The objects whose rows a SELECT reads: the export offers them. */
const EXPORTABLE: ReadonlySet<DbObjectKindVM> = new Set(["table", "view", "materialized_view"]);

function Chevron({ open, hidden = false, onToggle }: { readonly open: boolean; readonly hidden?: boolean; readonly onToggle?: () => void }) {
  if (hidden) return <span className="size-[var(--icon-xs)] shrink-0" aria-hidden />;
  const Icon = open ? ChevronDown : ChevronRight;
  const icon = <Icon className="size-[var(--icon-xs)] text-icon-muted" strokeWidth={1.5} aria-hidden />;
  if (!onToggle) return <span className="inline-flex shrink-0">{icon}</span>;
  // The disclosure triangle is the one thing a click closes a connection with; it must not also select the row.
  return (
    <span
      aria-hidden
      data-part="db-disclosure"
      className="-m-1 inline-flex shrink-0 cursor-pointer rounded-xs p-1 hover:bg-hover-wash"
      onClick={(event) => {
        event.stopPropagation();
        onToggle();
      }}
    >
      {icon}
    </span>
  );
}

/** The warning mark of a node that read only part of what it lists; its text is the tooltip and the accessible name. */
function WarningMark({ warnings }: { readonly warnings: readonly DbWarningVM[] }) {
  if (warnings.length === 0) return null;
  const text = [...new Set(warnings.map(catalogWarningText))].join(" ");
  return (
    <Tooltip content={text} side="right">
      <span data-part="db-warning" role="img" aria-label={`Warning: ${text}`} className="inline-flex shrink-0 text-status-warning">
        <TriangleAlert className="size-[var(--icon-xs)]" strokeWidth={1.75} aria-hidden />
      </span>
    </Tooltip>
  );
}

function EngineTile({ conn }: { readonly conn: DbConnectionVM }) {
  const tag = useEngines().byWire(conn.engine).tag;
  return (
    <span aria-hidden className="inline-flex shrink-0">
      <Badge code className="px-xs text-[10px]">
        {tag}
      </Badge>
    </span>
  );
}

function ColorDot({ color }: { readonly color: string }) {
  // The dot is painted from the palette token that the stored color names; a color that is not one of the choices is an empty ring that keeps the row's alignment.
  const paint = dotClass(color);
  return <span aria-hidden data-part="db-color-dot" className={cn("size-2 shrink-0 rounded-full", paint ?? "border border-border-subtle")} />;
}

interface ItemProps {
  readonly row: DbTreeRow;
  readonly focused: boolean;
  readonly actions: DbRowActions;
  readonly expanded?: boolean;
  readonly selected?: boolean;
  readonly disabled?: boolean;
  readonly title?: string;
  readonly onActivate: (event: MouseEvent) => void;
  readonly className?: string;
  readonly children: ReactNode;
}

function Item({ row, focused, actions, expanded, selected, disabled, title, onActivate, className, children }: ItemProps) {
  const item = (
    <div
      role="treeitem"
      tabIndex={focused ? 0 : -1}
      aria-level={row.depth + 1}
      aria-expanded={expanded}
      aria-selected={selected ?? false}
      aria-setsize={actions.positions.get(row.key)?.size}
      aria-posinset={actions.positions.get(row.key)?.pos}
      aria-disabled={disabled || undefined}
      data-row-key={row.key}
      data-part="db-row"
      data-kind={row.kind}
      style={indent(row.depth)}
      onClick={onActivate}
      onKeyDown={(event) => actions.onKeyDown(event, row)}
      className={cn(ROW_CLASS, selected && "bg-selected-wash", disabled && "cursor-default opacity-[var(--opacity-disabled)]", className)}
    >
      {children}
    </div>
  );
  // The hint is a kit tooltip; the row's own text stays its accessible name.
  return title ? (
    <Tooltip content={title} side="right">
      {item}
    </Tooltip>
  ) : (
    item
  );
}

function ConnectionMenu({ conn, children, actions }: { readonly conn: DbConnectionVM; readonly children: ReactNode; readonly actions: DbRowActions }) {
  return (
    <ContextMenu>
      <ContextMenuTrigger render={<div className="min-w-0" />}>{children}</ContextMenuTrigger>
      <ContextMenuContent data-part="db-context-menu" side="bottom" align="start">
        <ContextMenuItem onClick={() => actions.refresh(conn, "", "")}>
          <RefreshCw strokeWidth={1.5} aria-hidden />
          Refresh
        </ContextMenuItem>
        <ContextMenuItem onClick={() => actions.duplicate(conn)}>
          <Copy strokeWidth={1.5} aria-hidden />
          Duplicate
        </ContextMenuItem>
        <ContextMenuItem onClick={() => actions.edit(conn)}>
          <Pencil strokeWidth={1.5} aria-hidden />
          Edit
        </ContextMenuItem>
        <ContextMenuItem variant="destructive" onClick={() => actions.remove(conn)}>
          <Trash2 strokeWidth={1.5} aria-hidden />
          Delete
        </ContextMenuItem>
        <ContextMenuSeparator />
        <ContextMenuItem onClick={() => actions.copyName(conn.name)}>
          <Copy strokeWidth={1.5} aria-hidden />
          Copy name
        </ContextMenuItem>
        <ContextMenuItem data-part="new-sql-file" onClick={() => actions.newSqlFile(conn, false)}>
          <FileCode strokeWidth={1.5} aria-hidden />
          New .sql file
        </ContextMenuItem>
        <ContextMenuItem data-part="new-sql-file-in" onClick={() => actions.newSqlFile(conn, true)}>
          <FileCode strokeWidth={1.5} aria-hidden />
          New .sql file in…
        </ContextMenuItem>
      </ContextMenuContent>
    </ContextMenu>
  );
}

function NodeMenu({
  name,
  onRefresh,
  onExport,
  children,
}: {
  readonly name: string;
  readonly onRefresh?: () => void;
  readonly onExport?: () => void;
  readonly children: ReactNode;
}) {
  return (
    <ContextMenu>
      <ContextMenuTrigger render={<div className="min-w-0" />}>{children}</ContextMenuTrigger>
      <ContextMenuContent data-part="db-context-menu" side="bottom" align="start">
        {onRefresh ? (
          <ContextMenuItem onClick={onRefresh}>
            <RefreshCw strokeWidth={1.5} aria-hidden />
            Refresh
          </ContextMenuItem>
        ) : null}
        {onExport ? (
          <ContextMenuItem data-part="db-export-item" onClick={onExport}>
            <FileDown strokeWidth={1.5} aria-hidden />
            Export…
          </ContextMenuItem>
        ) : null}
        <ContextMenuItem data-name={name} onClick={() => navigator.clipboard?.writeText(name).catch(() => undefined)}>
          Copy name
        </ContextMenuItem>
      </ContextMenuContent>
    </ContextMenu>
  );
}

export function DbTreeRowView({ row, focused, actions }: { readonly row: DbTreeRow; readonly focused: boolean; readonly actions: DbRowActions }) {
  switch (row.kind) {
    case "group":
      return (
        // A heading the keyboard skips and a screen reader still reads: a disabled item of the tree.
        <div
          role="treeitem"
          tabIndex={-1}
          aria-level={1}
          aria-disabled="true"
          aria-selected="false"
          data-part="db-group"
          className="flex h-7 items-center gap-sm px-2 pt-1 text-caption font-medium text-fg-subtle select-none"
        >
          <span className="truncate">{row.label}</span>
          <Badge>{row.count}</Badge>
        </div>
      );
    case "connection": {
      const { conn } = row;
      const badge = conn.envLabel === "" ? null : envBadge(conn.envLabel);
      return (
        <ConnectionMenu conn={conn} actions={actions}>
          <Item
            row={row}
            focused={focused}
            actions={actions}
            expanded={row.expandable ? row.expanded : undefined}
            selected={actions.selectedId === conn.id}
            // Clicking the row opens its form and opens the node; it never closes it. The disclosure triangle and Left close it.
            onActivate={() => {
              actions.edit(conn);
              if (row.expandable && !row.expanded) actions.toggle(row);
            }}
          >
            <Chevron open={row.expanded} hidden={!row.expandable} onToggle={row.expandable ? () => actions.toggle(row) : undefined} />
            <ColorDot color={conn.color} />
            <EngineTile conn={conn} />
            <span className="min-w-0 flex-1 truncate font-medium">
              <ServerText text={conn.name} />
            </span>
            {badge ? (
              <span data-part="db-env" data-env={conn.envLabel}>
                <Badge
                  variant={badge.variant}
                  status={badge.variant === "status" ? badge.status : undefined}
                  hue={badge.variant === "hue" ? badge.hue : undefined}
                >
                  <ServerText text={conn.envLabel} className="break-normal" max={16} />
                </Badge>
              </span>
            ) : null}
          </Item>
        </ConnectionMenu>
      );
    }
    case "database":
      return (
        <NodeMenu name={row.label} onRefresh={() => actions.refresh(row.conn, row.database, "")}>
          <Item row={row} focused={focused} actions={actions} expanded={row.expanded} onActivate={() => actions.toggle(row)}>
            <Chevron open={row.expanded} />
            <DatabaseIcon className={ICON} strokeWidth={1.5} aria-hidden />
            <ServerText text={row.label} className="flex-1 truncate" />
          </Item>
        </NodeMenu>
      );
    case "schema": {
      const locked = !row.schema.accessible;
      return (
        <NodeMenu name={row.schema.name.name} onRefresh={locked ? undefined : () => actions.refresh(row.conn, row.database, row.schema.name.name)}>
          <Item
            row={row}
            focused={focused}
            actions={actions}
            expanded={locked ? undefined : row.expanded}
            disabled={locked}
            title={locked ? "This user may not use this schema." : row.schema.comment ? visibleText(row.schema.comment, 200) : undefined}
            onActivate={() => (locked ? undefined : actions.toggle(row))}
          >
            <Chevron open={row.expanded} hidden={locked} />
            {locked ? <Lock className={ICON} strokeWidth={1.5} aria-hidden /> : <Layers className={ICON} strokeWidth={1.5} aria-hidden />}
            <ServerText text={row.schema.name.display} className="flex-1 truncate" />
            <WarningMark warnings={row.warnings} />
          </Item>
        </NodeMenu>
      );
    }
    case "folder":
      return (
        <Item row={row} focused={focused} actions={actions} expanded={row.expanded} onActivate={() => actions.toggle(row)}>
          <Chevron open={row.expanded} />
          <Folder className={ICON} strokeWidth={1.5} aria-hidden />
          <span className="min-w-0 flex-1 truncate">{FOLDER_LABEL[row.folder]}</span>
          <span className="kit-tabular shrink-0 text-caption text-fg-subtle">{row.count}</span>
        </Item>
      );
    case "object": {
      const Icon = KIND_ICON[row.object.kind] ?? Sigma;
      return (
        <NodeMenu
          name={row.object.name.name}
          // The export opens a session on the connection's own database, so a table of another database cannot go through it.
          onExport={
            EXPORTABLE.has(row.object.kind) && (row.database === "" || row.database === row.conn.database)
              ? () => actions.exportObject(row.conn, row.schema.name, row.object.name.name)
              : undefined
          }
        >
          <Item row={row} focused={focused} actions={actions} onActivate={() => actions.openObject(row)}>
            <Chevron open={false} hidden />
            <Icon className={ICON} strokeWidth={1.5} aria-hidden />
            <ServerText text={row.object.name.display} className="flex-1 truncate" />
            <WarningMark warnings={row.warnings} />
          </Item>
        </NodeMenu>
      );
    }
    case "status":
      return <StatusRow row={row} actions={actions} />;
  }
}

function StatusRow({ row, actions }: { readonly row: Extract<DbTreeRow, { kind: "status" }>; readonly actions: DbRowActions }) {
  const base = "flex h-6 items-center gap-2 pe-2 text-caption";
  const style = indent(row.depth + 1);
  if (row.status === "loading") {
    return (
      <div
        role="treeitem"
        tabIndex={-1}
        aria-disabled="true"
        aria-level={row.depth + 1}
        data-part="db-status"
        data-status="loading"
        style={style}
        className={cn(base, "text-fg-subtle")}
      >
        <Spinner size="sm" />
        {row.text}
      </div>
    );
  }
  if (row.status === "error" && row.failure) {
    const needsPassword = row.failure.kind === "password_required";
    const conn = row.retryKey ? actions.connectionOf(row.retryKey.split(":")[1] ?? "") : undefined;
    return (
      <div
        role="treeitem"
        tabIndex={-1}
        aria-disabled="true"
        aria-level={row.depth + 1}
        data-part="db-status"
        data-status="error"
        style={style}
        className={cn(base, "text-status-danger")}
      >
        <span className="min-w-0 truncate">{dbFailureText(row.failure)}</span>
        <Button
          size="xs"
          variant="link"
          className="shrink-0"
          onClick={() => (needsPassword && conn ? actions.askPassword(conn) : row.retryKey && actions.retry(row.retryKey))}
        >
          {needsPassword ? "Enter password" : "Retry"}
        </Button>
      </div>
    );
  }
  return (
    <div
      role="none"
      data-part="db-status"
      data-status={row.status}
      style={style}
      className={cn(base, row.status === "note" ? "text-status-warning" : "text-fg-subtle")}
    >
      {row.status === "note" ? <TriangleAlert className="size-[var(--icon-xs)] shrink-0" strokeWidth={1.75} aria-hidden /> : null}
      <span className="min-w-0 truncate">{row.text}</span>
    </div>
  );
}
