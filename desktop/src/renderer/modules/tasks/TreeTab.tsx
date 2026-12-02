import { ChevronDown, ChevronRight, Clock, Cpu } from "lucide-react";
import { memo, type ReactNode, useMemo, useState } from "react";
import { Button, Card, CardContent, CardHeader, CardTitle, EmptyState, GraphCanvas, type GraphNodeSpec } from "../../../kit";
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
  const ring = focused
    ? "ring-2 ring-focus-border"
    : node.state === "failed"
      ? "ring-status-danger/60"
      : badge.tone === "warning"
        ? "ring-status-warning/60"
        : "";
  const role = node.hierarchyRole === "lead" ? "Orchestrator" : node.catalogRole || node.hierarchyRole;
  return (
    <div data-part="agent-card" data-task={node.taskId} data-state={node.state} className="relative">
      <Card
        size="sm"
        className={`cursor-pointer gap-sm bg-surface-raised shadow-xs transition-shadow hover:shadow-md ${ring} ${badge.dim ? "opacity-60" : ""}`}
      >
        <CardHeader className="grid-cols-[auto_1fr_auto] items-center gap-x-sm">
          <AgentAvatar name={roleName(node)} tone={threadStatus(node.state).tone} />
          <div className="flex min-w-0 flex-col">
            <CardTitle className="truncate">{roleName(node)}</CardTitle>
            <span className="truncate text-caption text-fg-subtle">{node.attempt > 1 ? `${role} · retry ${node.attempt}` : role}</span>
          </div>
          <StateBadge style={badge} />
        </CardHeader>
        <CardContent>
          <p className="m-0 line-clamp-2 min-h-[2.5rem] text-small text-fg-muted">{node.goal}</p>
        </CardContent>
        <CardContent className="flex items-center gap-md border-t border-border-subtle pt-sm text-caption text-fg-muted">
          <span className="flex min-w-0 items-center gap-xs">
            <Cpu className="size-3.5 shrink-0" strokeWidth={1.5} aria-hidden />
            <span className="truncate">{node.model || "default model"}</span>
          </span>
          <span className="ml-auto flex shrink-0 items-center gap-xs">
            <Clock className="size-3.5" strokeWidth={1.5} aria-hidden />
            {formatElapsed(node.elapsedMs)}
          </span>
        </CardContent>
      </Card>
      {childCount > 0 ? (
        <button
          type="button"
          aria-label={collapsed ? `Expand ${childCount} hidden` : "Collapse"}
          aria-expanded={!collapsed}
          className="nodrag nopan absolute -bottom-3 left-1/2 flex h-6 -translate-x-1/2 items-center gap-xxs rounded-full border border-border bg-surface-raised px-sm text-caption text-fg-muted shadow-xs hover:bg-fill-soft-hover"
          onClick={(event) => {
            event.stopPropagation();
            onToggle(node.taskId);
          }}
        >
          {collapsed ? <ChevronRight className="size-3" aria-hidden /> : <ChevronDown className="size-3" aria-hidden />}
          {collapsed ? childCount : null}
        </button>
      ) : null}
    </div>
  );
});
