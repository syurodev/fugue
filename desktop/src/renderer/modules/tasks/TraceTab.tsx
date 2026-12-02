import { useMemo } from "react";
import { EmptyState } from "../../../kit";
import { formatElapsed, formatOffset, roleName, type TaskNodeVM, type TeamViewVM, traceModel } from "../../data";
import { useNow } from "./useNow";

export interface TraceTabProps {
  readonly view: TeamViewVM;
  readonly onOpenAgent: (taskId: string) => void;
}

interface BarTone {
  readonly solid: string;
  readonly soft: string;
}

const INFO: BarTone = { solid: "bg-status-info", soft: "bg-status-info/25" };
const WARNING: BarTone = { solid: "bg-status-warning", soft: "bg-status-warning/25" };
const BAR: Record<string, BarTone> = {
  failed: { solid: "bg-status-danger", soft: "bg-status-danger/25" },
  done: { solid: "bg-status-success", soft: "bg-status-success/25" },
  needs_you: WARNING,
  asking: WARNING,
};

const barTone = (state: string): BarTone => BAR[state] ?? INFO;

const SPAN_FAILED = new Set(["failed", "denied"]);

/** The Trace tab: one bar per agent across the team's time window, with the agent's tool calls drawn inside it. */
export function TraceTab({ view, onOpenAgent }: TraceTabProps) {
  const running = view.tasks.some((t) => t.startedAtMs > 0 && t.endedAtMs <= 0);
  const now = useNow(1000, running);
  const model = useMemo(() => traceModel(view.tasks, now), [view.tasks, now]);
  if (model.endMs === 0) return <EmptyState title="No trace yet" description="Each agent's run appears here once it starts." />;
  const total = model.endMs - model.startMs;
  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-auto px-md pb-md" data-part="trace-tab">
      <div className="grid grid-cols-[10rem_minmax(0,1fr)_4rem] items-end gap-md py-xs text-caption uppercase text-fg-subtle">
        <span>Agent</span>
        <span className="relative h-4" aria-hidden>
          {model.ticks.map((t) => (
            <span key={t} className="absolute -translate-x-0 normal-case" style={{ left: `${(t / total) * 100}%` }}>
              {formatOffset(t)}
            </span>
          ))}
        </span>
        <span className="text-right">Time</span>
      </div>
      {model.rows.map((row) => (
        <TraceLine key={row.node.taskId} node={row.node} left={row.left} width={row.width} unlisted={row.unlisted} spans={row.spans} onOpen={onOpenAgent} />
      ))}
    </div>
  );
}

interface TraceLineProps {
  readonly node: TaskNodeVM;
  readonly left: number;
  readonly width: number;
  readonly unlisted: number;
  readonly spans: ReturnType<typeof traceModel>["rows"][number]["spans"];
  readonly onOpen: (taskId: string) => void;
}

function TraceLine({ node, left, width, unlisted, spans, onOpen }: TraceLineProps) {
  const tone = barTone(node.state);
  return (
    <button
      type="button"
      data-part="trace-row"
      data-task={node.taskId}
      className="grid grid-cols-[10rem_minmax(0,1fr)_4rem] items-center gap-md rounded-md px-0 py-xs text-left hover:bg-hover-wash"
      onClick={() => onOpen(node.taskId)}
    >
      <span className="truncate text-label text-fg">{node.name || roleName(node)}</span>
      <span className="relative h-3 rounded-full bg-fill-soft">
        {width > 0 ? (
          <span className={`absolute inset-y-0 overflow-hidden rounded-full ${tone.soft}`} style={{ left: `${left * 100}%`, width: `${width * 100}%` }}>
            {spans.map((s, i) => (
              <span
                // biome-ignore lint/suspicious/noArrayIndexKey: spans are positional and never reordered
                key={i}
                className={`absolute inset-y-0 ${SPAN_FAILED.has(s.span.status) ? "bg-status-danger" : tone.solid}`}
                style={{ left: `${((s.left - left) / width) * 100}%`, width: `${(s.width / width) * 100}%` }}
                title={`${s.span.name} · ${s.span.status}`}
              />
            ))}
          </span>
        ) : null}
      </span>
      <span className="text-right text-caption text-fg-muted">
        {unlisted > 0 ? `+${unlisted} · ` : ""}
        {formatElapsed(node.elapsedMs)}
      </span>
    </button>
  );
}
