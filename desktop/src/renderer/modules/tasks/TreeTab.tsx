import { ChevronDown, ChevronRight } from "lucide-react";
import { memo, useMemo, useState } from "react";
import { Badge, Button, EmptyState } from "../../../kit";
import {
  ancestorsOf,
  buildTree,
  flattenTree,
  formatElapsed,
  roleName,
  stateBadge,
  summarizeTree,
  type TaskNodeVM,
  type TeamViewVM,
  type TreeRow,
} from "../../data";
import { StateBadge } from "./TeamBadge";

export interface TreeTabProps {
  readonly view: TeamViewVM;
  readonly onOpenAgent: (taskId: string) => void;
  readonly onReview: () => void;
}

/** The Tree tab: the summary bar, then every agent as a card under the one that spawned it. */
export function TreeTab({ view, onOpenAgent, onReview }: TreeTabProps) {
  const [collapsed, setCollapsed] = useState<ReadonlySet<string>>(new Set());
  const [focus, setFocus] = useState("");
  const roots = useMemo(() => buildTree(view.tasks), [view.tasks]);
  const rows = useMemo(() => flattenTree(roots, collapsed), [roots, collapsed]);
  const summary = useMemo(() => summarizeTree(view.tasks), [view.tasks]);
  const toggle = (id: string) =>
    setCollapsed((c) => {
      const next = new Set(c);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  const reveal = (id: string) => {
    setCollapsed((c) => {
      const hidden = ancestorsOf(view.tasks, id).filter((a) => c.has(a));
      if (hidden.length === 0) return c;
      const next = new Set(c);
      for (const a of hidden) next.delete(a);
      return next;
    });
    setFocus(id);
    requestAnimationFrame(() => document.getElementById(`agent-${id}`)?.scrollIntoView({ block: "center" }));
  };
  if (view.tasks.length === 0) return <EmptyState title="No agents yet" description="The team's agents appear here once the plan is approved." />;
  return (
    <div className="flex min-h-0 flex-1 flex-col" data-part="tree-tab">
      <div className="flex flex-wrap items-center gap-sm border-b border-border px-md py-sm" data-part="tree-summary">
        <span className="text-small text-fg-muted">{`${summary.agentCount} agents · ${summary.runningCount} running`}</span>
        {summary.needsYou.length > 0 ? (
          <Button size="xs" variant="ghost" onClick={() => reveal(summary.needsYou[0]?.taskId ?? "")}>
            {`${summary.needsYou.length} need you`}
          </Button>
        ) : null}
        {summary.failed.length > 0 ? (
          <Button size="xs" variant="ghost" onClick={() => reveal(summary.failed[0]?.taskId ?? "")}>
            {`${summary.failed.length} failed`}
          </Button>
        ) : null}
        {view.summary.waitingReason === "final_review" || view.summary.state === "final_review" ? (
          <Button size="xs" variant="primary" onClick={onReview}>
            Review &amp; integrate
          </Button>
        ) : null}
      </div>
      <ul className="m-0 flex min-h-0 flex-1 list-none flex-col gap-xs overflow-auto p-md" data-part="tree-list">
        {rows.map((row) => (
          <AgentCard key={row.node.taskId} row={row} focused={focus === row.node.taskId} onToggle={toggle} onOpen={onOpenAgent} />
        ))}
      </ul>
    </div>
  );
}

interface AgentCardProps {
  readonly row: TreeRow;
  readonly focused: boolean;
  readonly onToggle: (id: string) => void;
  readonly onOpen: (id: string) => void;
}

export const AgentCard = memo(function AgentCard({ row, focused, onToggle, onOpen }: AgentCardProps) {
  const { node, depth, childCount, collapsed } = row;
  const badge = stateBadge(node.state);
  return (
    <li id={`agent-${node.taskId}`} style={{ marginLeft: `calc(${depth} * var(--space-lg))` }} data-part="agent-card" data-state={node.state}>
      <div className={`flex items-center gap-sm rounded-lg border p-sm ${focused ? "border-focus" : "border-border-subtle"} ${badge.dim ? "opacity-70" : ""}`}>
        {childCount > 0 ? (
          <button
            type="button"
            aria-label={collapsed ? "Expand" : "Collapse"}
            aria-expanded={!collapsed}
            className="shrink-0 text-icon-muted"
            onClick={() => onToggle(node.taskId)}
          >
            {collapsed ? <ChevronRight className="size-4" aria-hidden /> : <ChevronDown className="size-4" aria-hidden />}
          </button>
        ) : (
          <span className="size-4 shrink-0" aria-hidden />
        )}
        <button type="button" className="flex min-w-0 flex-1 flex-col text-left" onClick={() => onOpen(node.taskId)}>
          <span className="flex items-center gap-sm">
            <span className="truncate text-label text-fg">{roleName(node)}</span>
            {node.attempt > 1 ? <Badge>{`attempt ${node.attempt}`}</Badge> : null}
          </span>
          <span className="truncate text-small text-fg-muted">{node.goal}</span>
          <AgentMeta node={node} />
        </button>
        {collapsed ? <Badge code>{`${childCount} hidden`}</Badge> : null}
        <StateBadge style={badge} />
      </div>
    </li>
  );
});

function AgentMeta({ node }: { readonly node: TaskNodeVM }) {
  const parts = [node.vendor && node.model ? `${node.vendor} · ${node.model}` : node.model, formatElapsed(node.elapsedMs)].filter((p) => p !== "" && p !== "—");
  return parts.length > 0 ? <span className="truncate text-caption text-fg-muted">{parts.join(" · ")}</span> : null;
}
