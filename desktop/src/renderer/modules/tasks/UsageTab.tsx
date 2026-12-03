import { useMemo } from "react";
import { EmptyState } from "../../../kit";
import { formatCost, formatTokens, roleName, type TeamViewVM, usageRows } from "../../data";

export interface UsageTabProps {
  readonly view: TeamViewVM;
  readonly onOpenAgent: (taskId: string) => void;
}

const COLS = "grid-cols-[minmax(0,1.4fr)_minmax(0,1fr)_4.5rem_4.5rem_4.5rem_5rem_minmax(3rem,0.6fr)_4.5rem]";

/** The Tokens & cost tab: what each agent spent, with its share of the largest cost and the cost of its whole branch. */
export function UsageTab({ view, onOpenAgent }: UsageTabProps) {
  const rows = useMemo(() => usageRows(view.tasks), [view.tasks]);
  if (!rows.some((r) => r.node.usage)) return <EmptyState title="No usage yet" description="Tokens and cost appear once the agents have run." />;
  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-auto px-md pb-md" data-part="usage-tab">
      <div className={`grid ${COLS} items-center gap-md py-xs text-caption uppercase text-fg-subtle`}>
        <span>Agent</span>
        <span>Model</span>
        <span className="text-right">Input</span>
        <span className="text-right">Output</span>
        <span className="text-right">Cached</span>
        <span className="text-right">Cost</span>
        <span aria-hidden />
        <span className="text-right">Branch</span>
      </div>
      {rows.map((r) => {
        const u = r.node.usage;
        return (
          <button
            key={r.node.taskId}
            type="button"
            data-part="usage-row"
            data-task={r.node.taskId}
            className={`grid ${COLS} items-center gap-md rounded-md py-xs text-left tabular-nums hover:bg-hover-wash`}
            onClick={() => onOpenAgent(r.node.taskId)}
          >
            <span className="truncate text-label text-fg">{r.node.name || roleName(r.node)}</span>
            <span className="truncate text-small text-fg-muted">{r.node.model || "—"}</span>
            <span className="text-right text-small text-fg-muted">{u ? formatTokens(u.inputTokens) : "—"}</span>
            <span className="text-right text-small text-fg-muted">{u ? formatTokens(u.outputTokens) : "—"}</span>
            <span className="text-right text-small text-fg-muted">{u ? formatTokens(u.cachedTokens) : "—"}</span>
            <span className="text-right text-small text-fg">{u ? formatCost(u.costMinor, u.currency) : "—"}</span>
            <span className="h-1.5 rounded-full bg-fill-soft" aria-hidden>
              <span className="block h-full rounded-full bg-fg-subtle" style={{ width: `${Math.max(r.share, r.share > 0 ? 0.04 : 0) * 100}%` }} />
            </span>
            <span className="text-right text-small text-fg-muted">{r.branchMinor !== null && u ? formatCost(r.branchMinor, u.currency) : ""}</span>
          </button>
        );
      })}
    </div>
  );
}
