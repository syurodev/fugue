import { FileText, Folder, Globe, HelpCircle, ListChecks, Pencil, Search, Terminal, Webhook, Wrench } from "lucide-react";
import type { ReactNode } from "react";
import {
  Badge,
  Button,
  Chip,
  cn,
  TraceCollapsible,
  TraceCollapsibleContent,
  TraceCollapsibleTrigger,
  TraceDescription,
  TraceIcon,
  TraceLine,
  TraceTitle,
} from "../../../../../kit";
import { displayView, type TranscriptItemVM, useBackgroundSessionTask, useStopSessionTask, workerLabel } from "../../../../data";
import { FileBadge } from "../../markdown/FileBadge";
import { useOpenState } from "../../viewStore";
import { inspectRow, type RowSpec, type RowVerb, resultText } from "../rowSpec";
import { useSessionContext } from "../SessionContext";
import { firstReasonLine } from "./outputModel";
import { hasDetails, ToolDetails } from "./ToolDetails";

const ICONS: Readonly<Record<RowVerb, typeof Wrench>> = {
  read: FileText,
  edited: Pencil,
  created: Pencil,
  deleted: Pencil,
  searched: Search,
  listed: Folder,
  ran: Terminal,
  fetched: Globe,
  web: Globe,
  committed: Pencil,
  subagent: Wrench,
  plan: ListChecks,
  approval: HelpCircle,
  question: HelpCircle,
  hook: Webhook,
  called: Wrench,
};

/** The object of a row: a file badge, a command, a search string. Objects use `Fg`, verbs `FgMuted`. */
function RowObject({ spec }: { readonly spec: RowSpec }): ReactNode {
  switch (spec.verb) {
    case "read":
    case "edited":
    case "created":
      return spec.path ? <FileBadge path={spec.path} lines={spec.lines} /> : null;
    case "deleted":
      return spec.path ? <FileBadge path={spec.path} struck /> : null;
    case "searched":
      return (
        <>
          <span className="truncate font-mono text-code-small text-fg">{spec.query}</span>
          {spec.dir ? (
            <>
              <span className="text-fg-muted">in</span>
              <FileBadge path={spec.dir} folder />
            </>
          ) : null}
        </>
      );
    case "listed":
      return <FileBadge path={spec.dir} folder />;
    case "ran":
      return <span className="truncate font-mono text-code-small text-fg">{spec.query}</span>;
    case "fetched":
      return <span className="truncate font-mono text-code-small text-fg">{spec.url}</span>;
    case "called":
      return <span className="truncate font-mono text-code-small text-fg">{spec.toolName}</span>;
    default:
      return spec.query ? <span className="truncate text-body text-fg">{spec.query}</span> : null;
  }
}

/** "+12 −5" in the shared line-count style; nothing when the file or turn changed no lines. */
export function DiffStat({ added, removed }: { readonly added: number; readonly removed: number }) {
  if (added === 0 && removed === 0) return null;
  return (
    <span className="kit-tabular shrink-0 font-mono text-code-small">
      {added > 0 ? <span className="text-status-success">+{added}</span> : null}
      {added > 0 && removed > 0 ? " " : null}
      {removed > 0 ? <span className="text-status-danger">−{removed}</span> : null}
    </span>
  );
}

function reasonOf(item: TranscriptItemVM): string {
  return firstReasonLine(displayView(item).text);
}

/** One tool row (v0.10), composed from the Trace recipe: icon, verb and object, the short result, and a chevron when it opens. */
export function ToolRow({ item, nestedItems = [] }: { readonly item: TranscriptItemVM; readonly nestedItems?: readonly TranscriptItemVM[] }) {
  const spec = inspectRow(item);
  const result = resultText(item);
  const failed = item.metadata.status === "failed";
  const running = result.text === "running…";
  const expandable = hasDetails(item, spec);
  const [open, setOpen] = useOpenState(`tool:${item.id}`, failed);
  const [nestedOpen, setNestedOpen] = useOpenState(`subagent:${item.id}`, running);
  const { sessionId, openInbox, subagentActivity, backgroundTaskControl } = useSessionContext();
  const stopTask = useStopSessionTask(sessionId);
  const backgroundTask = useBackgroundSessionTask(sessionId);
  const Icon = ICONS[spec.verb];
  const worker = workerLabel(item.metadata.workerId);
  const reason = failed ? reasonOf(item) : "";
  const liveSubagentCount = spec.verb === "subagent" && subagentActivity?.parentItemId === item.id ? subagentActivity.events : 0;
  const tallyCount = Math.max(nestedItems.length, liveSubagentCount);
  const canControlTask = Boolean(backgroundTaskControl) && running && !spec.action;

  const line = (
    <TraceLine status={failed ? "error" : running ? "running" : undefined} className={spec.warning ? "text-status-warning" : undefined}>
      <TraceIcon>
        <Icon strokeWidth={1.5} />
      </TraceIcon>
      <TraceTitle className="flex items-center gap-sm">
        <span className="shrink-0 text-body">{spec.label}</span>
        <RowObject spec={spec} />
      </TraceTitle>
      <DiffStat added={spec.added} removed={spec.removed} />
      {worker ? <Chip readOnly label={worker.label} title={worker.title} /> : null}
      {tallyCount > 0 ? (
        <Badge variant="neutral" data-part="subagent-tally">
          {tallyCount} {tallyCount === 1 ? "step" : "steps"}
        </Badge>
      ) : null}
      {result.text && !spec.warning ? (
        <TraceDescription className={cn("text-small", result.danger && "text-status-danger")}>{result.text}</TraceDescription>
      ) : null}
    </TraceLine>
  );

  return (
    <div
      data-part="tool-row"
      data-verb={spec.verb}
      data-state={failed ? "failed" : spec.warning ? "waiting" : "ok"}
      className={cn("flex min-w-0 flex-col rounded-md", failed && "bg-danger-soft px-sm py-xs", spec.warning && "bg-tone-warning-bg px-sm py-xs")}
    >
      <div className="flex min-h-[var(--row-height)] min-w-0 items-center justify-between gap-sm">
        {expandable ? (
          <TraceCollapsible open={open} onOpenChange={setOpen} className="min-w-0">
            <TraceCollapsibleTrigger>{line}</TraceCollapsibleTrigger>
            <TraceCollapsibleContent>
              {reason ? <p className="m-0 mb-xs text-small text-status-danger">{reason}</p> : null}
              <ToolDetails item={item} spec={spec} />
            </TraceCollapsibleContent>
          </TraceCollapsible>
        ) : (
          line
        )}
        {spec.action ? (
          <Button size="xs" variant="ghost" onClick={openInbox}>
            {spec.action}
          </Button>
        ) : null}
        {canControlTask ? (
          <div className="flex shrink-0 items-center gap-xs" data-part="task-controls">
            <Button
              size="xs"
              variant="ghost"
              disabled={backgroundTask.isPending}
              onClick={() => backgroundTask.mutate(item.id)}
              aria-label="Send task to background"
            >
              Background
            </Button>
            {item.metadata.taskId !== "" ? (
              <Button size="xs" variant="ghost" disabled={stopTask.isPending} onClick={() => stopTask.mutate(item.metadata.taskId)} aria-label="Stop task">
                Stop
              </Button>
            ) : null}
          </div>
        ) : null}
      </div>
      {nestedItems.length > 0 ? (
        <TraceCollapsible open={nestedOpen} onOpenChange={setNestedOpen} data-part="subagent-nested" className="ml-sm border-l border-border-subtle pl-md">
          <TraceCollapsibleTrigger>
            <TraceLine>
              <TraceTitle className="text-small text-fg-muted">
                {nestedItems.length} nested {nestedItems.length === 1 ? "action" : "actions"}
              </TraceTitle>
            </TraceLine>
          </TraceCollapsibleTrigger>
          <TraceCollapsibleContent className="flex flex-col gap-xs pt-xs">
            {nestedItems.map((child) => (
              <ToolRow key={child.id} item={child} />
            ))}
          </TraceCollapsibleContent>
        </TraceCollapsible>
      ) : null}
      {reason && !expandable ? <p className="m-0 pl-6 text-small text-status-danger">{reason}</p> : null}
    </div>
  );
}
