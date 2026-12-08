import { Bot, ChevronDown, ChevronRight, GitBranch, Users } from "lucide-react";
import { type KeyboardEvent, type MouseEvent, type ReactNode, useMemo, useRef, useState } from "react";
import { Avatar, AvatarFallback, Badge, cn, Tooltip } from "../../kit";
import { ageOf, sessionStatusLine } from "./sessionListModel";
import { type RowState, rowLabel, rowState, stateLabel, type TreeKey, type TreeNode, treeMove, type VisibleRow, visibleRows } from "./sidebarTree";
import type { SessionItem } from "./types";

export interface SessionTreeProps {
  /** Names the tree for a screen reader. */
  readonly label: string;
  readonly nodes: readonly TreeNode[];
  /** Groups the user collapsed. */
  readonly collapsed: ReadonlySet<string>;
  /** A filter is typed: every group is open and cannot be collapsed. */
  readonly forceOpen: boolean;
  readonly activeSessionId?: string;
  readonly now: number;
  readonly onToggleGroup: (key: string) => void;
  readonly onSelectSession: (session: SessionItem, options: { readonly newSlot: boolean }) => void;
}

const STATE_DOT: Record<RowState, string> = {
  ready: "bg-status-success",
  running: "bg-status-info",
  needs_approval: "bg-status-warning",
  waiting: "bg-status-warning",
  failed: "bg-status-danger",
  closed: "bg-fg-subtle",
};

const NAV_KEYS: ReadonlySet<string> = new Set(["ArrowDown", "ArrowUp", "ArrowLeft", "ArrowRight", "Home", "End"]);

/** The 1-letter mark of a vendor. Text on a neutral disc: the app has no vendor artwork, and the name is in the row's label. */
const VENDOR_MARK: Readonly<Record<string, string>> = { claude: "C", codex: "X", agy: "A" };

function VendorMark({ vendor }: { readonly vendor: string }) {
  const letter = VENDOR_MARK[vendor];
  if (!letter) return <Bot className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />;
  return (
    <Avatar size="sm" className="size-4 data-[size=sm]:size-4" aria-hidden>
      <AvatarFallback className="text-[9px] leading-none">{letter}</AvatarFallback>
    </Avatar>
  );
}

function Dot({ state }: { readonly state: RowState }) {
  return <span className={cn("inline-block size-1.5 shrink-0 rounded-full", STATE_DOT[state])} aria-hidden />;
}

const INDENT_PX = 14;

/**
 * One workspace's sessions as an ARIA tree (FUG-230): branch rows, then lead and lone sessions, then members.
 * One tab stop: the focused row is the only one in the tab order, and the arrow keys move within the tree.
 * Rows are flat in the DOM, each carrying its level, its place among its siblings and whether it is open.
 */
export function SessionTree({ label, nodes, collapsed, forceOpen, activeSessionId, now, onToggleGroup, onSelectSession }: SessionTreeProps) {
  const rows = useMemo(() => visibleRows(nodes, collapsed, forceOpen), [nodes, collapsed, forceOpen]);
  const [focusKey, setFocusKey] = useState<string | null>(null);
  const treeRef = useRef<HTMLDivElement>(null);
  const activeKey = rows.find((r) => r.node.session?.id === activeSessionId && r.node.kind !== "branch")?.node.key;
  const tabKey = rows.some((r) => r.node.key === focusKey) ? focusKey : (activeKey ?? rows[0]?.node.key);

  const focusRow = (key: string) => {
    setFocusKey(key);
    for (const el of treeRef.current?.querySelectorAll<HTMLElement>("[data-tree-key]") ?? []) {
      if (el.dataset.treeKey === key) el.focus();
    }
  };
  const activate = (row: VisibleRow, event: { readonly metaKey: boolean; readonly ctrlKey: boolean }) => {
    const session = row.node.session;
    if (session) onSelectSession(session, { newSlot: event.metaKey || event.ctrlKey });
    else onToggleGroup(row.node.key);
  };
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>, row: VisibleRow) => {
    if (event.altKey || event.metaKey || event.ctrlKey || event.shiftKey) return;
    if (event.target !== event.currentTarget) return;
    if (event.key === "Enter" || event.key === " ") {
      event.preventDefault();
      activate(row, event);
      return;
    }
    if (!NAV_KEYS.has(event.key)) return;
    event.preventDefault();
    const move = treeMove(rows, row.node.key, event.key as TreeKey);
    if (move.toggle && !forceOpen) onToggleGroup(move.toggle.key);
    if (move.focus) focusRow(move.focus);
  };

  return (
    <div ref={treeRef} role="tree" aria-label={label} data-part="session-tree" className="flex min-w-0 flex-col gap-0.5">
      {rows.map((row) => (
        <TreeRow
          key={row.node.key}
          row={row}
          selected={row.node.kind !== "branch" && row.node.session?.id === activeSessionId}
          tabbable={row.node.key === tabKey}
          now={now}
          canToggle={!forceOpen}
          onFocus={() => setFocusKey(row.node.key)}
          onKeyDown={(event) => onKeyDown(event, row)}
          onActivate={(event) => activate(row, event)}
          onToggle={() => onToggleGroup(row.node.key)}
        />
      ))}
    </div>
  );
}

interface TreeRowProps {
  readonly row: VisibleRow;
  readonly selected: boolean;
  readonly tabbable: boolean;
  readonly now: number;
  readonly canToggle: boolean;
  readonly onFocus: () => void;
  readonly onKeyDown: (event: KeyboardEvent<HTMLDivElement>) => void;
  readonly onActivate: (event: MouseEvent<HTMLDivElement>) => void;
  readonly onToggle: () => void;
}

function TreeRow({ row, selected, tabbable, now, canToggle, onFocus, onKeyDown, onActivate, onToggle }: TreeRowProps) {
  const { node } = row;
  const { primary, secondary, trailing, icon, tooltip } = rowParts(node, now);
  const chevron = row.expandable && canToggle ? (row.expanded ? ChevronDown : ChevronRight) : null;
  const Chevron = chevron;
  return (
    <Tooltip content={tooltip} side="right">
      <div
        role="treeitem"
        data-part={node.kind === "branch" ? "sidebar-branch" : "sidebar-item"}
        data-kind={node.kind}
        data-tree-key={node.key}
        aria-label={rowLabel(node, now)}
        aria-level={node.level}
        aria-posinset={row.posInSet}
        aria-setsize={row.setSize}
        aria-expanded={row.expandable ? row.expanded : undefined}
        aria-selected={node.kind === "branch" ? undefined : selected}
        aria-current={selected ? "true" : undefined}
        tabIndex={tabbable ? 0 : -1}
        onFocus={onFocus}
        onKeyDown={onKeyDown}
        onClick={onActivate}
        style={{ paddingLeft: 10 + (node.level - 1) * INDENT_PX }}
        className={cn(
          "kit-focus-ring flex min-h-8 w-full min-w-0 cursor-pointer items-center justify-between gap-2 rounded-md py-1 pr-2.5 text-left transition-colors duration-[var(--duration-snappy)]",
          selected ? "bg-selected-wash" : "hover:bg-hover-wash active:bg-pressed-wash",
        )}
      >
        <span className="flex min-w-0 flex-1 items-center gap-2">
          {Chevron ? (
            <span
              data-part="tree-chevron"
              aria-hidden
              className="-ml-1 inline-flex shrink-0 items-center text-icon-muted"
              onClick={(event) => {
                event.stopPropagation();
                onToggle();
              }}
            >
              <Chevron className="size-[var(--icon-xs)]" strokeWidth={1.5} />
            </span>
          ) : null}
          <span className="inline-flex shrink-0 items-center text-icon-muted">{icon}</span>
          <span className="flex min-w-0 flex-1 flex-col">
            <span className={cn("truncate", node.kind === "branch" ? "text-small font-medium text-fg" : "text-body text-fg")}>{primary}</span>
            {secondary ? <span className="truncate text-caption text-fg-muted">{secondary}</span> : null}
          </span>
        </span>
        {trailing ? <span className="inline-flex shrink-0 items-center">{trailing}</span> : null}
      </div>
    </Tooltip>
  );
}

interface RowParts {
  readonly primary: string;
  readonly secondary: ReactNode;
  readonly trailing: ReactNode;
  readonly icon: ReactNode;
  readonly tooltip: string;
}

const ICON = "size-[var(--icon-sm)]";

const pending = (s: SessionItem): ReactNode =>
  s.pendingCount && s.pendingCount > 0 ? (
    <Badge variant="status" status="warning" className="px-1.5 py-0 text-caption">
      {s.pendingCount}
    </Badge>
  ) : null;

const stateLine = (state: RowState, text: string): ReactNode => (
  <span className="flex min-w-0 items-center gap-1">
    <Dot state={state} />
    <span className="min-w-0 truncate">{text}</span>
  </span>
);

function rowParts(node: TreeNode, now: number): RowParts {
  if (node.kind === "branch") {
    const where = node.worktreeFolder ? ` · worktree ${node.worktreeFolder}` : "";
    return {
      primary: node.branch ?? "",
      secondary: node.worktreeFolder ?? null,
      trailing: <span className="text-caption text-fg-subtle">{node.sessionCount}</span>,
      icon: <GitBranch className={ICON} strokeWidth={1.5} aria-hidden />,
      tooltip: `${node.branch}${where}`,
    };
  }
  const s = node.session as SessionItem;
  const state = rowState(s);
  if (node.kind === "member") {
    const role = s.roleName || s.title;
    const model = s.model || "model unknown";
    const age = ageOf(s, now);
    return {
      primary: role,
      secondary: (
        <span className="flex min-w-0 items-center gap-1">
          <Dot state={state} />
          <span className="shrink-0">{stateLabel(state)}</span>
          <span className="min-w-0 truncate">· {model}</span>
        </span>
      ),
      trailing: (
        <span className="flex items-center gap-1.5">
          {pending(s)}
          {age ? <span className="text-caption text-fg-subtle">{age}</span> : null}
        </span>
      ),
      icon: <VendorMark vendor={s.vendor} />,
      tooltip: `${role} · ${s.title} · ${s.vendor} ${s.model} · ${stateLabel(state)}${s.statusDetail && !s.closed ? ` ${s.statusDetail}` : ""}`,
    };
  }
  if (node.kind === "lead") {
    const combined = node.combined ?? "closed";
    const members = `${node.memberCount} member${node.memberCount === 1 ? "" : "s"}`;
    return {
      primary: s.title,
      secondary: stateLine(combined, `${s.roleName || "lead"} · ${members} · ${stateLabel(combined)}`),
      trailing: pending(s),
      icon: <Users className={ICON} strokeWidth={1.5} aria-hidden />,
      tooltip: `${s.title} · team lead · ${members} · ${stateLabel(combined)}`,
    };
  }
  return {
    primary: s.title,
    secondary: stateLine(s.closed ? "closed" : s.status, sessionStatusLine(s, now)),
    trailing: pending(s),
    icon: <Bot className={ICON} strokeWidth={1.5} aria-hidden />,
    tooltip: s.title,
  };
}
