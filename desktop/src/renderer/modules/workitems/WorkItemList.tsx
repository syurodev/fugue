// The main slot's work item list (task-hub §8.1): grouped rows, a filter and
// Display bar, sticky group headers and the J/K/Enter/Esc/slash/N keyboard.

import { Bot, ChevronDown, ChevronRight, ListFilter, RefreshCw } from "lucide-react";
import { type ReactNode, useCallback, useEffect, useMemo, useRef } from "react";
import {
  Banner,
  Button,
  IconButton,
  Menu,
  MenuCheckboxItem,
  MenuGroup,
  MenuGroupLabel,
  MenuRadioGroup,
  MenuRadioItem,
  MenuSeparator,
  ScrollArea,
  SlotContainer,
  TextField,
  Tooltip,
} from "../../../kit";
import { useVendorSessions, useWorkItemDetails, useWorkItems, useWorkItemsRefresh, workItemFailureText } from "../../data";
import { type SlotProps, useSlotActions, useSlotChrome, useSlotShortcut } from "../../slot";
import { useWorkitemsView, workitemsViewStore } from "./viewStore";
import { WorkItemRow } from "./WorkItemRow";
import {
  COLUMN_LABELS,
  type ColumnId,
  GROUPING_LABELS,
  type GroupingMode,
  groupItems,
  matchesQuery,
  moveSelection,
  type RowGroupVM,
  runningAgentsOf,
  viewListFilter,
  visibleRowIds,
} from "./workitemsModel";

export function WorkItemList(_props: SlotProps) {
  const chrome = useSlotChrome();
  const actions = useSlotActions();
  const viewId = useWorkitemsView((state) => state.viewId);
  const query = useWorkitemsView((state) => state.query);
  const display = useWorkitemsView((state) => state.display);
  const selectedItemId = useWorkitemsView((state) => state.selectedItemId);

  const list = useWorkItems(viewListFilter(viewId));
  const items = useMemo(() => (list.data ?? []).filter((item) => matchesQuery(item, query)), [list.data, query]);
  const details = useWorkItemDetails(items.map((item) => item.itemId));
  const { refresh } = useWorkItemsRefresh();

  const sessions = useVendorSessions();
  const runningIds = useMemo(
    () => new Set((sessions.data ?? []).filter((session) => session.state === "running").map((session) => session.sessionId)),
    [sessions.data],
  );

  const searchRef = useRef<HTMLInputElement | null>(null);
  const selectItem = workitemsViewStore.getState().selectItem;
  const setQuery = workitemsViewStore.getState().setQuery;
  const setGrouping = workitemsViewStore.getState().setGrouping;
  const setColumn = workitemsViewStore.getState().setColumn;
  const setGroupCollapsed = workitemsViewStore.getState().setGroupCollapsed;

  const groups = useMemo(() => groupItems(items, display.grouping, { details, workspaceName: () => "" }), [items, display.grouping, details]);
  const rowIds = useMemo(() => visibleRowIds(groups, display), [groups, display]);
  // The first paint with data never animates; rows that join afterwards fade in (ui-kit §3.7).
  const paintedRef = useRef(false);
  useEffect(() => {
    if (!list.isLoading && list.data !== undefined) paintedRef.current = true;
  }, [list.isLoading, list.data]);

  // A filter or grouping change that drops the selection anchors on the first row.
  useEffect(() => {
    if (selectedItemId !== null && !rowIds.includes(selectedItemId)) selectItem(null);
  }, [rowIds, selectedItemId, selectItem]);

  const openDetail = useCallback(
    (itemId: string) => {
      const item = items.find((entry) => entry.itemId === itemId);
      if (!item) return;
      actions.openInNewSlot({ kind: "workitems", title: item.key, subtitle: item.title || undefined, itemId });
    },
    [actions, items],
  );

  const newSession = useCallback(
    (itemId: string) => {
      const item = items.find((entry) => entry.itemId === itemId);
      if (!item) return;
      actions.openInNewSlot({
        kind: "session",
        title: "New session",
        workspaceId: item.workspaceId,
        draft: { vendor: "", model: "", effort: "", rootName: "", prompt: item.key },
      });
    },
    [actions, items],
  );

  // TH-E10: J/K move, Enter opens the detail, Esc clears the filter, / focuses search, N opens a session.
  useSlotShortcut("j", () => selectItem(moveSelection(rowIds, selectedItemId, 1)));
  useSlotShortcut("k", () => selectItem(moveSelection(rowIds, selectedItemId, -1)));
  useSlotShortcut("enter", () => selectedItemId && openDetail(selectedItemId));
  useSlotShortcut("escape", () => setQuery(""));
  useSlotShortcut("/", () => {
    const el = searchRef.current;
    if (!el) return;
    // Focusing inside the keydown handler loses to the frame's follow-up focus work; defer it one tick.
    window.requestAnimationFrame(() => el.focus());
  });
  useSlotShortcut("n", () => selectedItemId && newSession(selectedItemId));

  const groupsView = (visible: readonly RowGroupVM[]): ReactNode[] =>
    visible.map((group) => {
      const collapsed = display.collapsed.has(group.id);
      return (
        <section key={group.id} data-testid="workitem-group" data-group-id={group.id} data-collapsed={collapsed || undefined}>
          <button
            type="button"
            aria-expanded={!collapsed}
            onClick={() => setGroupCollapsed(group.id, !collapsed)}
            className="kit-focus-ring sticky top-0 z-sticky flex h-[var(--control-sm)] w-full items-center gap-xs rounded-none border-b border-border-subtle bg-canvas-bg px-md text-left"
          >
            {collapsed ? (
              <ChevronRight className="size-[var(--icon-xs)] text-icon-muted" strokeWidth={1.5} aria-hidden />
            ) : (
              <ChevronDown className="size-[var(--icon-xs)] text-icon-muted" strokeWidth={1.5} aria-hidden />
            )}
            <span className="text-caption font-medium text-fg-muted">{group.label}</span>
            <span className="kit-tabular text-caption text-fg-subtle">{group.items.length}</span>
          </button>
          {collapsed ? null : (
            <ul aria-label={group.label} className="flex flex-col">
              {group.items.map((item) => (
                <WorkItemRow
                  key={item.itemId}
                  item={item}
                  detail={details.get(item.itemId)}
                  runningAgents={runningAgentsOf(details.get(item.itemId), runningIds)}
                  display={display}
                  selected={item.itemId === selectedItemId}
                  animate={paintedRef.current}
                  onSelect={() => selectItem(item.itemId)}
                  onOpen={() => openDetail(item.itemId)}
                />
              ))}
            </ul>
          )}
        </section>
      );
    });

  const failureText = workItemFailureText(list.error);

  return (
    <SlotContainer
      chrome={chrome}
      layout="flush"
      scroll="virtual"
      loading={list.isLoading && !list.data}
      error={list.error && !list.data ? failureText : null}
      onRetry={list.error && !list.data ? list.refetch : undefined}
      banner={list.error && list.data ? <Banner kind="danger" message={failureText ?? "The work item call failed."} /> : undefined}
      empty={items.length === 0}
      emptyProps={{
        icon: <Bot className="size-[var(--icon-md)]" strokeWidth={1.5} aria-hidden />,
        title: "No work items",
        description: "Work items appear here from Jira keys in prompts, branches and pull requests.",
        testId: "workitems-empty",
      }}
    >
      <div className="flex min-h-0 flex-1 flex-col" data-part="workitems-list">
        <div className="flex flex-wrap items-center gap-sm border-b border-border-subtle px-md py-xs" data-testid="workitems-toolbar">
          <TextField
            ref={searchRef}
            variant="search"
            ariaLabel="Filter work items"
            placeholder="Filter work items..."
            value={query}
            onValueChange={setQuery}
            className="max-w-72 min-w-[120px] flex-1"
          />
          <DisplayMenu grouping={display.grouping} columns={display.columns} onGrouping={setGrouping} onColumn={setColumn} />
          <Tooltip content="Refresh from Jira and GitHub">
            <IconButton
              size="sm"
              variant="ghost"
              label="Refresh work items"
              onClick={() => refresh(items.map((item) => item.itemId))}
              icon={<RefreshCw className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
            />
          </Tooltip>
        </div>
        <ScrollArea className="min-h-0 flex-1">
          <div className="flex min-h-full flex-col pb-lg">{groupsView(groups)}</div>
        </ScrollArea>
      </div>
    </SlotContainer>
  );
}

interface DisplayMenuProps {
  readonly grouping: GroupingMode;
  readonly columns: Readonly<Record<ColumnId, boolean>>;
  readonly onGrouping: (grouping: GroupingMode) => void;
  readonly onColumn: (column: ColumnId, visible: boolean) => void;
}

function DisplayMenu({ grouping, columns, onGrouping, onColumn }: DisplayMenuProps) {
  return (
    <Menu
      trigger={
        <Button size="sm" variant="ghost" icon={<ListFilter className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}>
          Display
        </Button>
      }
      align="end"
    >
      <MenuGroup>
        <MenuGroupLabel>Group by</MenuGroupLabel>
        <MenuRadioGroup value={grouping} onValueChange={(value) => onGrouping(value as GroupingMode)}>
          {(Object.keys(GROUPING_LABELS) as GroupingMode[]).map((mode) => (
            <MenuRadioItem key={mode} value={mode}>
              {GROUPING_LABELS[mode]}
            </MenuRadioItem>
          ))}
        </MenuRadioGroup>
      </MenuGroup>
      <MenuSeparator />
      <MenuGroup>
        <MenuGroupLabel>Columns</MenuGroupLabel>
        {(Object.keys(COLUMN_LABELS) as ColumnId[]).map((column) => (
          <MenuCheckboxItem key={column} checked={columns[column]} onCheckedChange={(checked) => onColumn(column, checked === true)}>
            {COLUMN_LABELS[column]}
          </MenuCheckboxItem>
        ))}
      </MenuGroup>
    </Menu>
  );
}
