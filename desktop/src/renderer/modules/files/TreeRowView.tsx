import { ChevronDown, ChevronRight, FolderGit2 } from "lucide-react";
import type { KeyboardEvent, MouseEvent, ReactNode } from "react";
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuTrigger, cn, FileTypeIcon } from "../../../kit";
import type { TreeRow } from "./filesModel";

export interface RowActions {
  readonly toggle: (row: Extract<TreeRow, { kind: "workspace" | "root" | "dir" }>) => void;
  readonly open: (row: Extract<TreeRow, { kind: "file" }>, side: boolean) => void;
  readonly retry: (row: Extract<TreeRow, { kind: "note" }>) => void;
  readonly onKeyDown: (event: KeyboardEvent<HTMLElement>, row: TreeRow) => void;
  readonly canOpen: boolean;
}

const INDENT_PX = 12;
const ROW_CLASS =
  "kit-focus-ring flex h-7 w-full min-w-0 cursor-pointer items-center gap-1.5 rounded-md pe-2 text-left text-small text-fg transition-colors duration-[var(--duration-snappy)] hover:bg-hover-wash active:bg-pressed-wash";

const indent = (depth: number) => ({ paddingInlineStart: `${depth * INDENT_PX + 6}px` });

function Chevron({ open }: { readonly open: boolean }) {
  const Icon = open ? ChevronDown : ChevronRight;
  return <Icon className="size-[var(--icon-xs)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />;
}

type EntryKind = Exclude<TreeRow, { kind: "note" }>;

interface ItemProps {
  readonly row: EntryKind;
  readonly focused: boolean;
  readonly actions: RowActions;
  /** Set on a row that opens and closes. */
  readonly expanded?: boolean;
  readonly ignored?: boolean;
  readonly title?: string;
  readonly disabled?: boolean;
  readonly onActivate: (event: MouseEvent) => void;
  readonly className?: string;
  readonly children: ReactNode;
}

/** One tree item: roving focus, the tree keys of `actions`, and a click that does what Enter does. */
function Item({ row, focused, actions, expanded, ignored, title, disabled, onActivate, className, children }: ItemProps) {
  return (
    <div
      role="treeitem"
      tabIndex={focused ? 0 : -1}
      aria-level={row.depth + 1}
      aria-expanded={expanded}
      aria-selected={false}
      aria-disabled={disabled || undefined}
      title={title}
      data-row-key={row.key}
      data-part="files-row"
      data-kind={row.kind}
      data-ignored={ignored || undefined}
      style={indent(row.depth)}
      onClick={onActivate}
      onKeyDown={(event) => actions.onKeyDown(event, row)}
      className={cn(ROW_CLASS, ignored && "text-fg-subtle", disabled && "cursor-default", className)}
    >
      {children}
    </div>
  );
}

/** One row of the Files tree. The row is a tree item: arrows move, Enter opens or toggles, the host never sees a click. */
export function TreeRowView({ row, focused, actions }: { readonly row: TreeRow; readonly focused: boolean; readonly actions: RowActions }) {
  if (row.kind === "note") return <NoteRow row={row} actions={actions} />;
  if (row.kind === "workspace") {
    return (
      <Item row={row} focused={focused} actions={actions} expanded={row.open} onActivate={() => actions.toggle(row)} className="font-medium">
        <Chevron open={row.open} />
        <FolderGit2 className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
        <span className="min-w-0 flex-1 truncate">{row.name}</span>
      </Item>
    );
  }
  if (row.kind === "root") {
    return (
      <Item row={row} focused={focused} actions={actions} expanded={row.open} onActivate={() => actions.toggle(row)}>
        <Chevron open={row.open} />
        <FileTypeIcon name={row.root.name} folder size="sm" />
        <span className="min-w-0 flex-1 truncate">{row.root.name}</span>
        {row.root.missing ? <span className="shrink-0 text-caption text-status-danger">missing</span> : null}
        {row.root.readOnly ? (
          <span data-part="read-only-label" className="shrink-0 rounded-xs border border-border-subtle px-1 text-caption text-fg-muted">
            read-only
          </span>
        ) : null}
      </Item>
    );
  }
  if (row.kind === "dir") {
    return (
      <Item row={row} focused={focused} actions={actions} expanded={row.open} ignored={row.ignored} onActivate={() => actions.toggle(row)}>
        <Chevron open={row.open} />
        <FileTypeIcon name={row.name} folder size="sm" className={cn(row.ignored && "opacity-60")} />
        <span className="min-w-0 flex-1 truncate">{row.name}</span>
      </Item>
    );
  }
  return <FileRowView row={row} focused={focused} actions={actions} />;
}

function FileRowView({ row, focused, actions }: { readonly row: Extract<TreeRow, { kind: "file" }>; readonly focused: boolean; readonly actions: RowActions }) {
  return (
    <ContextMenu>
      <ContextMenuTrigger render={<div className="min-w-0" />}>
        <Item
          row={row}
          focused={focused}
          actions={actions}
          ignored={row.ignored}
          title={row.path}
          disabled={!actions.canOpen}
          onActivate={(event) => actions.open(row, event.ctrlKey || event.metaKey)}
        >
          {/* The chevron's width, so file names line up with folder names. */}
          <span className="size-[var(--icon-xs)] shrink-0" aria-hidden />
          <FileTypeIcon name={row.name} size="sm" className={cn(row.ignored && "opacity-60")} />
          <span className="min-w-0 flex-1 truncate">{row.name}</span>
        </Item>
      </ContextMenuTrigger>
      <ContextMenuContent data-part="files-context-menu" side="bottom" align="start">
        <ContextMenuItem disabled={!actions.canOpen} onClick={() => actions.open(row, false)}>
          Open
        </ContextMenuItem>
        <ContextMenuItem disabled={!actions.canOpen} onClick={() => actions.open(row, true)}>
          Open to the side
        </ContextMenuItem>
      </ContextMenuContent>
    </ContextMenu>
  );
}

function NoteRow({ row, actions }: { readonly row: Extract<TreeRow, { kind: "note" }>; readonly actions: RowActions }) {
  return (
    <div
      data-part="files-note"
      role="none"
      style={indent(row.depth + 1)}
      className={cn("flex h-6 items-center gap-2 pe-2 text-caption", row.tone === "danger" ? "text-status-danger" : "text-fg-subtle")}
    >
      <span className="min-w-0 truncate">{row.text}</span>
      {row.retry ? (
        <button
          type="button"
          onClick={() => actions.retry(row)}
          className="kit-focus-ring shrink-0 cursor-pointer rounded-xs text-fg-muted underline hover:text-fg"
        >
          Retry
        </button>
      ) : null}
    </div>
  );
}
