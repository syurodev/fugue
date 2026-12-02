import { ChevronDown, ChevronRight } from "lucide-react";
import { memo, type ReactNode, useMemo, useState } from "react";
import { Badge, Button, EmptyState, GraphCanvas, type GraphNodeSpec } from "../../../kit";
import {
  ancestorsOf,
  formatElapsed,
  GRAPH_NODE_HEIGHT,
  GRAPH_NODE_WIDTH,
  type GraphPlacement,
  layoutTeamGraph,
  roleName,
  stateBadge,
  summarizeTree,
  type TeamViewVM,
  threadStatus,
} from "../../data";
import { AgentAvatar } from "./AgentAvatar";
import { StateBadge } from "./TeamBadge";

export interface TreeTabProps {
  readonly view: TeamViewVM;
  readonly onOpenAgent: (taskId: string) => void;
  readonly onReview: () => void;
  /** The inspector of the picked agent, floated over the right edge of the canvas. */
  readonly inspector?: ReactNode;
}

/** The Tree tab: the summary bar, then every agent as a node under the one that spawned it. */
export function TreeTab({ view, onOpenAgent, onReview, inspector }: TreeTabProps) {
  const [collapsed, setCollapsed] = useState<ReadonlySet<string>>(new Set());
  const [focus, setFocus] = useState<{ readonly id: string; readonly nonce: number } | null>(null);
  const graph = useMemo(() => layoutTeamGraph(view.tasks, collapsed), [view.tasks, collapsed]);
  const summary = useMemo(() => summarizeTree(view.tasks), [view.tasks]);
  const focusedId = focus?.id ?? "";

  const nodes = useMemo<readonly GraphNodeSpec[]>(() => {
    const toggle = (id: string) =>
      setCollapsed((c) => {
        const next = new Set(c);
        if (!next.delete(id)) next.add(id);
        return next;
      });
    return graph.placements.map((p) => ({
      id: p.node.taskId,
      x: p.x,
      y: p.y,
      width: GRAPH_NODE_WIDTH,
      height: GRAPH_NODE_HEIGHT,
      content: <AgentNode placement={p} focused={focusedId === p.node.taskId} onToggle={toggle} />,
    }));
  }, [graph.placements, focusedId]);
  const edges = useMemo(() => graph.links.map((l) => ({ id: l.id, source: l.source, target: l.target, tone: l.tone })), [graph.links]);

  const reveal = (id: string) => {
    setCollapsed((c) => {
      const hidden = ancestorsOf(view.tasks, id).filter((a) => c.has(a));
      if (hidden.length === 0) return c;
      const next = new Set(c);
      for (const a of hidden) next.delete(a);
      return next;
    });
    setFocus((f) => ({ id, nonce: (f?.nonce ?? 0) + 1 }));
  };

  if (view.tasks.length === 0) return <EmptyState title="No agents yet" description="The team's agents appear here once the plan is approved." />;
  const inReview = view.summary.waitingReason === "final_review" || view.summary.state === "final_review";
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
        {inReview ? (
          <Button size="xs" variant="primary" onClick={onReview}>
            Review &amp; integrate
          </Button>
        ) : null}
      </div>
      <div className="relative min-h-0 flex-1">
        <GraphCanvas ariaLabel="Team tree" nodes={nodes} edges={edges} focus={focus} onSelect={onOpenAgent} />
        {inspector ? <div className="absolute inset-y-md right-md w-[22rem] max-w-[calc(100%-2rem)]">{inspector}</div> : null}
      </div>
    </div>
  );
}

interface AgentNodeProps {
  readonly placement: GraphPlacement;
  readonly focused: boolean;
  readonly onToggle: (id: string) => void;
}

export const AgentNode = memo(function AgentNode({ placement, focused, onToggle }: AgentNodeProps) {
  const { node, childCount, collapsed } = placement;
  const badge = stateBadge(node.state);
  const border = node.state === "failed" ? "border-status-danger" : badge.tone === "warning" ? "border-status-warning" : "border-border";
  const meta = [node.model, formatElapsed(node.elapsedMs)].filter((p) => p !== "" && p !== "—").join(" · ");
  return (
    <div data-part="agent-card" data-task={node.taskId} data-state={node.state} className={badge.dim ? "opacity-60" : undefined}>
      <div className="mb-xxs flex items-center gap-xs px-xxs text-caption uppercase text-fg-subtle">
        <span className="truncate">{node.hierarchyRole === "lead" ? "Orchestrator" : node.catalogRole || node.hierarchyRole}</span>
        {node.attempt > 1 ? <span>{`· retry ${node.attempt}`}</span> : null}
      </div>
      <div className={`flex cursor-pointer flex-col gap-xs rounded-lg border bg-surface-raised p-sm ${border} ${focused ? "ring-2 ring-focus-border" : ""}`}>
        <div className="flex items-center gap-xs">
          {childCount > 0 ? (
            <button
              type="button"
              aria-label={collapsed ? "Expand" : "Collapse"}
              aria-expanded={!collapsed}
              className="nodrag nopan shrink-0 text-icon-muted"
              onClick={(event) => {
                event.stopPropagation();
                onToggle(node.taskId);
              }}
            >
              {collapsed ? <ChevronRight className="size-4" aria-hidden /> : <ChevronDown className="size-4" aria-hidden />}
            </button>
          ) : null}
          <AgentAvatar name={roleName(node)} tone={threadStatus(node.state).tone} />
          <span className="min-w-0 flex-1 truncate text-label text-fg">{roleName(node)}</span>
          <StateBadge style={badge} />
        </div>
        <span className="truncate text-small text-fg-muted">{node.goal}</span>
        <div className="flex items-center justify-between rounded-sm bg-fill-soft px-xs py-xxs text-caption text-fg-muted">
          <span className="truncate">{meta}</span>
          {collapsed ? <Badge code>{`${childCount} hidden`}</Badge> : null}
        </div>
      </div>
    </div>
  );
});
