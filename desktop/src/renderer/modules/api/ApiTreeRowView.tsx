// One row of the API tree (FUG-351): a folder or a request. The row is a tree item: arrows move, Enter opens, F2 renames, Delete asks
// to delete, Shift+F10 or the menu key opens the context menu. Names render through ServerText; the rename field is a plain input.

import { ChevronDown, ChevronRight, Copy, Folder, FolderInput, FolderPlus, Pencil, Plus, Trash2 } from "lucide-react";
import { type KeyboardEvent, type ReactNode, useRef, useState } from "react";
import { ContextMenu, ContextMenuContent, ContextMenuItem, ContextMenuSeparator, ContextMenuTrigger, cn, Input, ServerText } from "../../../kit";
import { MethodChip } from "./MethodChip";
import type { ApiTreeRow, RequestRow } from "./model/tree";

export interface ApiRowActions {
  readonly toggle: (row: ApiTreeRow) => void;
  readonly open: (row: RequestRow) => void;
  readonly startRename: (row: RequestRow) => void;
  /** `refocus` is false when the field lost focus to somewhere the user chose: the row must not take it back. */
  readonly commitRename: (row: RequestRow, name: string, refocus: boolean) => void;
  readonly cancelRename: (row: RequestRow) => void;
  readonly duplicate: (row: RequestRow) => void;
  readonly move: (row: RequestRow) => void;
  readonly remove: (row: RequestRow) => void;
  readonly newRequestIn: (folder: string) => void;
  readonly newFolderIn: (folder: string) => void;
  readonly onKeyDown: (event: KeyboardEvent<HTMLElement>, row: ApiTreeRow) => void;
  readonly selectedPath: string | undefined;
  readonly renamingPath: string | null;
  /** Each item's place among its siblings: the list is virtualized, so the screen reader cannot count the rows itself. */
  readonly positions: ReadonlyMap<string, { readonly pos: number; readonly size: number }>;
}

const INDENT_PX = 12;
const ROW_CLASS =
  "kit-focus-ring flex h-7 w-full min-w-0 cursor-pointer items-center gap-1.5 rounded-md pe-2 text-left text-small text-fg transition-colors duration-[var(--duration-snappy)] hover:bg-hover-wash active:bg-pressed-wash";
const ICON = "size-[var(--icon-sm)] shrink-0 text-icon-muted";

function RenameField({ row, actions }: { readonly row: RequestRow; readonly actions: ApiRowActions }) {
  const [text, setText] = useState(row.name);
  // Enter and the blur that follows it as the field unmounts must save once.
  const finished = useRef(false);
  const finish = (save: boolean, refocus: boolean) => {
    if (finished.current) return;
    finished.current = true;
    if (save) actions.commitRename(row, text, refocus);
    else actions.cancelRename(row);
  };
  return (
    <Input
      autoFocus
      aria-label={`Rename ${row.name}`}
      value={text}
      onValueChange={setText}
      onFocus={(event) => event.currentTarget.select()}
      onBlur={() => finish(true, false)}
      onKeyDown={(event) => {
        // The Enter that ends a composition is the input method's; it must not save the half-typed name.
        if (event.nativeEvent.isComposing) return;
        event.stopPropagation();
        if (event.key === "Enter") finish(true, true);
        else if (event.key === "Escape") finish(false, true);
      }}
      className="h-6 min-w-0 flex-1 px-1.5 text-small"
    />
  );
}

function RowMenu({ children, row, actions }: { readonly children: ReactNode; readonly row: ApiTreeRow; readonly actions: ApiRowActions }) {
  return (
    <ContextMenu>
      <ContextMenuTrigger render={<div className="min-w-0" />}>{children}</ContextMenuTrigger>
      <ContextMenuContent data-part="api-context-menu" side="bottom" align="start">
        {row.kind === "folder" ? (
          <>
            <ContextMenuItem onClick={() => actions.newRequestIn(row.path)}>
              <Plus strokeWidth={1.5} aria-hidden />
              New request here
            </ContextMenuItem>
            <ContextMenuItem onClick={() => actions.newFolderIn(row.path)}>
              <FolderPlus strokeWidth={1.5} aria-hidden />
              New folder here
            </ContextMenuItem>
          </>
        ) : (
          <>
            <ContextMenuItem onClick={() => actions.startRename(row)}>
              <Pencil strokeWidth={1.5} aria-hidden />
              Rename
            </ContextMenuItem>
            <ContextMenuItem onClick={() => actions.duplicate(row)}>
              <Copy strokeWidth={1.5} aria-hidden />
              Duplicate
            </ContextMenuItem>
            <ContextMenuItem onClick={() => actions.move(row)}>
              <FolderInput strokeWidth={1.5} aria-hidden />
              Move to…
            </ContextMenuItem>
            <ContextMenuSeparator />
            <ContextMenuItem variant="destructive" onClick={() => actions.remove(row)}>
              <Trash2 strokeWidth={1.5} aria-hidden />
              Delete
            </ContextMenuItem>
          </>
        )}
      </ContextMenuContent>
    </ContextMenu>
  );
}

export function ApiTreeRowView({ row, focused, actions }: { readonly row: ApiTreeRow; readonly focused: boolean; readonly actions: ApiRowActions }) {
  const place = actions.positions.get(row.key);
  const indent = { paddingInlineStart: `${row.depth * INDENT_PX + 6}px` };
  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => actions.onKeyDown(event, row);

  if (row.kind === "folder") {
    const Chevron = row.expanded ? ChevronDown : ChevronRight;
    return (
      <RowMenu row={row} actions={actions}>
        <div
          role="treeitem"
          tabIndex={focused ? 0 : -1}
          aria-level={row.depth + 1}
          aria-setsize={place?.size}
          aria-posinset={place?.pos}
          aria-expanded={row.expanded}
          aria-selected={false}
          data-row-key={row.key}
          data-kind="folder"
          data-part="api-row"
          style={indent}
          onKeyDown={onKeyDown}
          onClick={() => actions.toggle(row)}
          className={ROW_CLASS}
        >
          <Chevron className="size-[var(--icon-xs)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
          <Folder className={ICON} strokeWidth={1.5} aria-hidden />
          <span className="min-w-0 flex-1 truncate">
            <ServerText text={row.name} />
          </span>
        </div>
      </RowMenu>
    );
  }

  const selected = actions.selectedPath === row.path;
  const renaming = actions.renamingPath === row.path;
  return (
    <RowMenu row={row} actions={actions}>
      <div
        role="treeitem"
        tabIndex={focused ? 0 : -1}
        aria-level={row.depth + 1}
        aria-setsize={place?.size}
        aria-posinset={place?.pos}
        aria-selected={selected}
        data-row-key={row.key}
        data-kind="request"
        data-part="api-row"
        style={indent}
        onKeyDown={onKeyDown}
        onClick={() => (renaming ? undefined : actions.open(row))}
        className={cn(ROW_CLASS, selected && "bg-selected-wash")}
      >
        <span className="size-[var(--icon-xs)] shrink-0" aria-hidden />
        <MethodChip method={row.method} className="w-9 shrink-0 justify-center px-xs text-[10px]" />
        {renaming ? (
          <RenameField row={row} actions={actions} />
        ) : (
          <span className="min-w-0 flex-1 truncate">
            <ServerText text={row.name} />
          </span>
        )}
      </div>
    </RowMenu>
  );
}
