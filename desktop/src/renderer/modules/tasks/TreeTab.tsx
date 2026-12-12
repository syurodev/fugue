import { ChevronDown, ChevronRight, CornerDownRight, MoreHorizontal } from "lucide-react";
import { memo, useCallback, useMemo, useRef, useState } from "react";
import { Badge, Button, cn, EmptyState, GraphCanvas, type GraphNodeSpec, IconButton, Menu, MenuItem } from "../../../kit";
import {
  ancestorsOf,
  type BudgetMeter,
  budgetMeters,
  budgetWarning,
  canFollowUp,
  followUpLabel,
  followUpOfLine,
  formatCost,
  formatElapsed,
  formatTokens,
  GRAPH_NODE_HEIGHT,
  GRAPH_NODE_WIDTH,
  layoutTeamGraph,
  meterText,
  nodeUsageText,
  type QuotaMeter,
  quotaLevels,
  quotaMeters,
  quotaWarning,
  roleName,
  stateBadge,
  summarizeTree,
  type TaskNodeVM,
  type TeamViewVM,
  totalTokens,
  type UsageLevel,
  useAccounts,
} from "../../data";
import { FollowUpPopover } from "./FollowUpPopover";
import { useNow } from "./useNow";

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

  const teamId = view.summary.teamId;
  const teamState = view.summary.state;
  const { accounts } = useAccounts();
  const quota = useMemo(() => quotaMeters(view.tasks, accounts), [view.tasks, accounts]);
  const levelOf = useMemo(() => quotaLevels(quota), [quota]);
  const timed = (view.budget?.maxDurationSeconds ?? 0) > 0;
  const now = useNow(TIME_TICK_MS, timed && teamState === "active");
  const meters = useMemo(() => budgetMeters(view, now), [view, now]);

  // The callbacks a card gets are stable (the latest tasks are read through a ref), so a card is drawn again only when its own task or its own flags change.
  const latestTasks = useRef(tasks);
  latestTasks.current = tasks;
  const reveal = useCallback((id: string) => {
    setCollapsed((c) => {
      const hidden = ancestorsOf(latestTasks.current, id).filter((a) => c.has(a));
      if (hidden.length === 0) return c;
      const next = new Set(c);
      for (const a of hidden) next.delete(a);
      return next;
    });
    setFocus((f) => ({ id, nonce: (f?.nonce ?? 0) + 1 }));
  }, []);
  const toggle = useCallback(
    (id: string) =>
      setCollapsed((c) => {
        const next = new Set(c);
        if (!next.delete(id)) next.add(id);
        return next;
      }),
    [],
  );
  const nodes = useMemo<readonly GraphNodeSpec[]>(
    () =>
      graph.placements.map((p) => {
        const of = followUpOfLine(p.node, tasks);
        return {
          id: p.node.taskId,
          x: p.x,
          y: p.y,
          width: GRAPH_NODE_WIDTH,
          height: GRAPH_NODE_HEIGHT,
          content: (
            <AgentNode
              node={p.node}
              childCount={p.childCount}
              collapsed={p.collapsed}
              focused={focusedId === p.node.taskId}
              quota={levelOf.get(p.node.vendor) ?? "ok"}
              onToggle={toggle}
              teamId={teamId}
              teamState={teamState}
              followAvailable={canFollowUp(p.node, teamState)}
              followOpen={followUpId === p.node.taskId}
              followOfText={of?.text ?? ""}
              followOfTarget={of?.targetId ?? ""}
              hasFollowOf={of !== null}
              onFollowOpen={setFollowUpId}
              onJump={reveal}
            />
          ),
        };
      }),
    [graph.placements, focusedId, followUpId, teamId, teamState, tasks, reveal, toggle, levelOf],
  );
  const edges = useMemo(() => graph.links.map((l) => ({ id: l.id, source: l.source, target: l.target, tone: "neutral" as const })), [graph.links]);

  if (view.tasks.length === 0) return <EmptyState title="No agents yet" description="The team's agents appear here once the plan is approved." />;
  const inReview = view.summary.waitingReason === "final_review" || view.summary.state === "final_review";
  return (
    <div className="flex min-h-0 flex-1 flex-col" data-part="tree-tab">
      <div className="flex flex-wrap items-center gap-sm px-md py-sm" data-part="tree-summary">
        <UsageStrip view={view} agentCount={summary.agentCount} runningCount={summary.runningCount} meters={meters} quota={quota} />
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

const TIME_TICK_MS = 15_000;

/** The counters of the summary bar: agents against the team budget, tokens and cost, time against the budget, and the quota of each vendor the agents run on. A limit that is near or used up is a badge; one that is fine is plain text. */
function UsageStrip({
  view,
  agentCount,
  runningCount,
  meters,
  quota,
}: {
  readonly view: TeamViewVM;
  readonly agentCount: number;
  readonly runningCount: number;
  readonly meters: readonly BudgetMeter[];
  readonly quota: readonly QuotaMeter[];
}) {
  const agents = meters.find((m) => m.kind === "agents");
  const time = meters.find((m) => m.kind === "time");
  const usage = view.totalUsage;
  const tokens = totalTokens(usage);
  return (
    <>
      <MeterText meter={agents} data-kind="agents">{`${agents ? meterText(agents) : `${agentCount} agents`} · ${runningCount} running`}</MeterText>
      {usage && (tokens > 0 || usage.currency !== "") ? (
        <span className="text-small text-fg-muted tabular-nums" data-part="usage-total" title="Tokens and cost of every agent">
          {`${formatTokens(tokens)} tokens`}
          {usage.currency !== "" ? <span className="text-fg">{` · ${formatCost(usage.costMinor, usage.currency)}`}</span> : null}
        </span>
      ) : null}
      {time ? <MeterText meter={time} data-kind="time">{`${meterText(time)} elapsed`}</MeterText> : null}
      {quota.map((q) => (
        <QuotaText key={q.vendor} meter={q} />
      ))}
    </>
  );
}

const LEVEL_STATUS: Record<Exclude<UsageLevel, "ok">, "warning" | "danger"> = { near: "warning", over: "danger" };

/** A budget figure: plain text while it is fine, a status badge with the sentence once it is near or used up. */
function MeterText({ meter, children, ...rest }: { readonly meter: BudgetMeter | undefined; readonly children: string; readonly "data-kind": string }) {
  const level = meter?.level ?? "ok";
  const warning = meter ? budgetWarning(meter) : null;
  if (level === "ok" || !warning) {
    return (
      <span className="text-small text-fg-muted tabular-nums" data-part="budget-meter" data-level="ok" {...rest}>
        {children}
      </span>
    );
  }
  return (
    <Badge variant="status" status={LEVEL_STATUS[level]} title={warning}>
      <span data-part="budget-meter" data-level={level} {...rest}>
        {children}
      </span>
    </Badge>
  );
}

function QuotaText({ meter }: { readonly meter: QuotaMeter }) {
  const warning = quotaWarning(meter);
  const text = `${meter.vendor} quota ${Math.round(meter.fraction * 100)}%`;
  if (meter.level === "ok" || !warning) {
    return (
      <span className="text-small text-fg-muted tabular-nums" data-part="quota-meter" data-level="ok" data-vendor={meter.vendor}>
        {text}
      </span>
    );
  }
  return (
    <Badge variant="status" status={LEVEL_STATUS[meter.level]} title={warning}>
      <span data-part="quota-meter" data-level={meter.level} data-vendor={meter.vendor}>
        {text}
      </span>
    </Badge>
  );
}

// Every prop is a primitive, an unchanged task object or a stable callback, so memo skips a card whose task and flags did not change
// (a sibling's usage tick, or the layout recomputing, draws only that sibling).
interface AgentNodeProps {
  readonly node: TaskNodeVM;
  readonly childCount: number;
  readonly collapsed: boolean;
  readonly focused: boolean;
  /** The severity of the quota of the account this agent runs on; tints its usage line. */
  readonly quota: UsageLevel;
  readonly onToggle: (id: string) => void;
  readonly teamId: string;
  readonly teamState: string;
  /** The card has a Follow up action: a done task in a team that is active or in final review. */
  readonly followAvailable: boolean;
  readonly followOpen: boolean;
  /** The "follow-up of" line of a follow-up card. */
  readonly hasFollowOf: boolean;
  readonly followOfText: string;
  readonly followOfTarget: string;
  readonly onFollowOpen: (taskId: string) => void;
  readonly onJump: (taskId: string) => void;
}

const USAGE_TONE: Record<UsageLevel, string> = { ok: "text-fg-muted", near: "text-status-warning", over: "text-status-danger" };

export const AgentNode = memo(function AgentNode({
  node,
  childCount,
  collapsed,
  focused,
  quota,
  onToggle,
  teamId,
  teamState,
  followAvailable,
  followOpen,
  hasFollowOf,
  followOfText,
  followOfTarget,
  onFollowOpen,
  onJump,
}: AgentNodeProps) {
  const badge = stateBadge(node.state);
  const role = node.hierarchyRole === "lead" ? "Orchestrator" : node.catalogRole || node.hierarchyRole;
  const tone = DOT[badge.tone] ?? DOT.neutral;
  const label = followUpLabel(node);
  const used = nodeUsageText(node.usage);
  return (
    <div data-part="agent-card" data-task={node.taskId} data-state={node.state} className="relative">
      <div
        className={`flex ${hasFollowOf ? "h-[94px]" : "h-[76px]"} cursor-pointer flex-col justify-center gap-xxs rounded-xl px-md ${followAvailable ? "pr-9" : ""} transition-colors ${focused ? "bg-fill-soft-hover" : "bg-fill-soft hover:bg-fill-soft-hover"} ${badge.dim ? "opacity-60" : ""}`}
      >
        <span className="flex items-center gap-sm">
          <span className={`size-2 shrink-0 rounded-full ${tone}`} role="img" aria-label={badge.label} />
          <span className="truncate text-label text-fg">{node.name || roleName(node)}</span>
          <span className="ml-auto shrink-0 text-caption text-fg-muted">{formatElapsed(node.elapsedMs)}</span>
        </span>
        {hasFollowOf ? (
          <>
            <button
              type="button"
              data-part="follow-up-line"
              className="nodrag nopan flex min-w-0 cursor-pointer items-center gap-xxs pl-[calc(0.5rem+var(--space-sm))] text-caption text-fg-muted underline-offset-2 hover:text-fg hover:underline disabled:cursor-default disabled:no-underline"
              disabled={followOfTarget === ""}
              onClick={(event) => {
                event.stopPropagation();
                onJump(followOfTarget);
              }}
            >
              <CornerDownRight className="size-3 shrink-0" aria-hidden />
              <span className="truncate">{followOfText}</span>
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
        {used ? (
          <span
            className={cn(
              "flex items-baseline gap-sm overflow-hidden whitespace-nowrap pl-[calc(0.5rem+var(--space-sm))] text-caption tabular-nums",
              USAGE_TONE[quota],
            )}
            data-part="agent-usage"
            data-level={quota}
            title={quota === "ok" ? used.detail : `${used.detail} · the ${node.vendor} quota is ${quota === "over" ? "at its limit" : "nearly used"}`}
          >
            <span>{used.tokens}</span>
            {used.cost !== "" ? <span className={quota === "ok" ? "text-fg" : undefined}>{used.cost}</span> : null}
          </span>
        ) : null}
      </div>
      {followAvailable ? (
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
            <MenuItem onClick={() => onFollowOpen(node.taskId)}>Follow up</MenuItem>
          </Menu>
          <FollowUpPopover
            teamId={teamId}
            teamState={teamState}
            node={node}
            open={followOpen}
            onOpenChange={(next) => onFollowOpen(next ? node.taskId : "")}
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
