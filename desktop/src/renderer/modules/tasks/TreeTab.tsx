import { ChevronDown, ChevronRight, CornerDownRight, MoreHorizontal } from "lucide-react";
import { memo, useCallback, useMemo, useState } from "react";
import { Button, EmptyState, GraphCanvas, type GraphNodeSpec, IconButton, Menu, MenuItem } from "../../../kit";
import {
  ancestorsOf,
  canFollowUp,
  followUpLabel,
  followUpOfLine,
  formatElapsed,
  GRAPH_NODE_HEIGHT,
  GRAPH_NODE_WIDTH,
  type GraphPlacement,
  layoutTeamGraph,
  roleName,
  stateBadge,
  summarizeTree,
  type TeamViewVM,
} from "../../data";
import { FollowUpPopover } from "./FollowUpPopover";

export interface TreeTabProps {
  readonly view: TeamViewVM;
  readonly onOpenAgent: (taskId: string) => void;
  readonly onReview: () => void;
}

/** The Tree tab: the summary bar, then every agent as a node under the one that spawned it. */
export function TreeTab({ view, onOpenAgent, onReview }: TreeTabProps) {
  const [collapsed, setCollapsed] = useState<ReadonlySet<string>>(new Set());
  const [followUpId, setFollowUpId] = useState("");
  const [focus, setFocus] = useState<{ readonly id: string; readonly nonce: number } | null>(null);
  const graph = useMemo(() => layoutTeamGraph(view.tasks, collapsed), [view.tasks, collapsed]);
  const summary = useMemo(() => summarizeTree(view.tasks), [view.tasks]);
  const focusedId = focus?.id ?? "";
  const tasks = view.tasks;

  const reveal = useCallback(
    (id: string) => {
      setCollapsed((c) => {
        const hidden = ancestorsOf(tasks, id).filter((a) => c.has(a));
        if (hidden.length === 0) return c;
        const next = new Set(c);
        for (const a of hidden) next.delete(a);
        return next;
      });
      setFocus((f) => ({ id, nonce: (f?.nonce ?? 0) + 1 }));
    },
    [tasks],
  );

  const teamId = view.summary.teamId;
  const teamState = view.summary.state;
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
      content: (
        <AgentNode
          placement={p}
          focused={focusedId === p.node.taskId}
          onToggle={toggle}
          follow={{
            teamId,
            teamState,
            available: canFollowUp(p.node, teamState),
            open: followUpId === p.node.taskId,
            of: followUpOfLine(p.node, tasks),
            onOpen: setFollowUpId,
            onJump: reveal,
          }}
        />
      ),
    }));
  }, [graph.placements, focusedId, followUpId, teamId, teamState, tasks, reveal]);
  const edges = useMemo(() => graph.links.map((l) => ({ id: l.id, source: l.source, target: l.target, tone: "neutral" as const })), [graph.links]);

  if (view.tasks.length === 0) return <EmptyState title="No agents yet" description="The team's agents appear here once the plan is approved." />;
  const inReview = view.summary.waitingReason === "final_review" || view.summary.state === "final_review";
  return (
    <div className="flex min-h-0 flex-1 flex-col" data-part="tree-tab">
      <div className="flex flex-wrap items-center gap-sm px-md py-sm" data-part="tree-summary">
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
      </div>
    </div>
  );
}

interface FollowUpProps {
  readonly teamId: string;
  readonly teamState: string;
  /** The card has a Follow up action: a done task in a team that is active or in final review. */
  readonly available: boolean;
  readonly open: boolean;
  /** The "follow-up of" line of a follow-up card. */
  readonly of: { readonly text: string; readonly targetId: string } | null;
  readonly onOpen: (taskId: string) => void;
  readonly onJump: (taskId: string) => void;
}

interface AgentNodeProps {
  readonly placement: GraphPlacement;
  readonly focused: boolean;
  readonly onToggle: (id: string) => void;
  readonly follow?: FollowUpProps;
}

export const AgentNode = memo(function AgentNode({ placement, focused, onToggle, follow }: AgentNodeProps) {
  const { node, childCount, collapsed } = placement;
  const badge = stateBadge(node.state);
  const role = node.hierarchyRole === "lead" ? "Orchestrator" : node.catalogRole || node.hierarchyRole;
  const tone = DOT[badge.tone] ?? DOT.neutral;
  const label = followUpLabel(node);
  return (
    <div data-part="agent-card" data-task={node.taskId} data-state={node.state} className="relative">
      <div
        className={`flex ${follow?.of ? "h-[78px]" : "h-[60px]"} cursor-pointer flex-col justify-center gap-xxs rounded-xl px-md ${follow?.available ? "pr-9" : ""} transition-colors ${focused ? "bg-fill-soft-hover" : "bg-fill-soft hover:bg-fill-soft-hover"} ${badge.dim ? "opacity-60" : ""}`}
      >
        <span className="flex items-center gap-sm">
          <span className={`size-2 shrink-0 rounded-full ${tone}`} role="img" aria-label={badge.label} />
          <span className="truncate text-label text-fg">{node.name || roleName(node)}</span>
          <span className="ml-auto shrink-0 text-caption text-fg-muted">{formatElapsed(node.elapsedMs)}</span>
        </span>
        {follow?.of ? (
          <>
            <button
              type="button"
              data-part="follow-up-line"
              className="nodrag nopan flex min-w-0 cursor-pointer items-center gap-xxs pl-[calc(0.5rem+var(--space-sm))] text-caption text-fg-muted underline-offset-2 hover:text-fg hover:underline disabled:cursor-default disabled:no-underline"
              disabled={follow.of.targetId === ""}
              onClick={(event) => {
                event.stopPropagation();
                follow.onJump(follow.of?.targetId ?? "");
              }}
            >
              <CornerDownRight className="size-3 shrink-0" aria-hidden />
              <span className="truncate">{follow.of.text}</span>
            </button>
            {label ? (
              <span
                className="truncate pl-[calc(0.5rem+var(--space-sm))] text-caption text-fg-subtle"
                data-part="follow-up-label"
                data-mode={label.mode}
                title={label.text}
              >
                {label.text}
              </span>
            ) : null}
          </>
        ) : (
          <span className="truncate pl-[calc(0.5rem+var(--space-sm))] text-caption text-fg-subtle">
            {[node.attempt > 1 ? `${role} · retry ${node.attempt}` : role, node.model, node.effort].filter(Boolean).join(" · ")}
          </span>
        )}
      </div>
      {follow?.available ? (
        // The menu and the box are portaled, but React still bubbles their clicks to the node, which would open the inspector.
        <span
          role="toolbar"
          aria-label="Card actions"
          className="nodrag nopan absolute top-1 right-1"
          onClick={(event) => event.stopPropagation()}
          onKeyDown={(event) => event.stopPropagation()}
        >
          <Menu
            align="end"
            trigger={<IconButton icon={<MoreHorizontal className="size-4" aria-hidden />} label={`Actions for ${node.name || roleName(node)}`} size="xs" />}
          >
            <MenuItem onClick={() => follow.onOpen(node.taskId)}>Follow up</MenuItem>
          </Menu>
          <FollowUpPopover
            teamId={follow.teamId}
            teamState={follow.teamState}
            node={node}
            open={follow.open}
            onOpenChange={(next) => follow.onOpen(next ? node.taskId : "")}
            trigger={<span className="pointer-events-none absolute inset-0" aria-hidden />}
          />
        </span>
      ) : null}
      {childCount > 0 ? (
        <button
          type="button"
          aria-label={collapsed ? `Expand ${childCount} hidden` : "Collapse"}
          aria-expanded={!collapsed}
          className="nodrag nopan absolute -bottom-2.5 left-1/2 flex h-5 -translate-x-1/2 items-center gap-xxs rounded-full bg-fill-soft-hover px-sm text-caption text-fg-muted hover:text-fg"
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

const DOT: Record<string, string> = {
  neutral: "bg-fg-subtle",
  info: "bg-status-info",
  success: "bg-status-success",
  warning: "bg-status-warning",
  danger: "bg-status-danger",
  violet: "bg-status-info",
};
