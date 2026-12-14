import { FileText, Folder, Globe, HelpCircle, ListChecks, Pencil, Search, Terminal, Webhook, Wrench } from "lucide-react";
import type { ReactNode } from "react";
import {
  Badge,
  Button,
  Chip,
  cn,
  Spinner,
  TraceCollapsible,
  TraceCollapsibleContent,
  TraceCollapsibleTrigger,
  TraceDescription,
  TraceIcon,
  TraceLine,
  TraceTitle,
} from "../../../../../kit";
import { displayView, type TranscriptItemVM, useBackgroundSessionTask, useStopSessionTask, workerLabel } from "../../../../data";
import { FileBadge } from "../../../../markdown";
import { useOpenState } from "../../viewStore";
import { inspectRow, type RowSpec, type RowVerb, resultText } from "../rowSpec";
import { useSessionContext } from "../SessionContext";
import { subagentPhase, subagentStatusLine } from "../subagentModel";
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
function RowObject({ spec, diff }: { readonly spec: RowSpec; readonly diff: string }): ReactNode {
  switch (spec.verb) {
    case "read":
      return spec.path ? <FileBadge path={spec.path} lines={spec.lines} /> : null;
    case "edited":
    case "created":
      // The tool's output is the diff when the vendor sent one; the File slot offers it as a Diff view of the file.
      return spec.path ? <FileBadge path={spec.path} lines={spec.lines} diff={diff || undefined} /> : null;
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

/** Background and Stop of a running task: beside the title, whether the row is open or closed. */
function TaskControls({ item, canBackground }: { readonly item: TranscriptItemVM; readonly canBackground: boolean }) {
  const { sessionId } = useSessionContext();
  const stopTask = useStopSessionTask(sessionId);
  const backgroundTask = useBackgroundSessionTask(sessionId);
  return (
    <div className="flex shrink-0 items-center gap-xs" data-part="task-controls">
      {canBackground ? (
        <Button
          size="xs"
          variant="ghost"
          disabled={backgroundTask.isPending}
          onClick={() => backgroundTask.mutate(item.id)}
          aria-label="Send task to background"
        >
          Background
        </Button>
      ) : null}
      {item.metadata.taskId !== "" ? (
        <Button size="xs" variant="ghost" disabled={stopTask.isPending} onClick={() => stopTask.mutate(item.metadata.taskId)} aria-label="Stop task">
          Stop
        </Button>
      ) : null}
    </div>
  );
}

/** One tool row (v0.10), composed from the Trace recipe: icon, verb and object, the short result, and a chevron when it opens. */
export function ToolRow({
  item,
  nestedItems = [],
  subagent = false,
}: {
  readonly item: TranscriptItemVM;
  readonly nestedItems?: readonly TranscriptItemVM[];
  /** The subagent Events list: a running step gets a spinner, a wash and an accent edge so it stands out among finished ones. */
  readonly subagent?: boolean;
}) {
  const spec = inspectRow(item);
  const status = subagentStatusLine(item);
  const result = status ?? resultText(item);
  const failed = item.metadata.status === "failed";
  const running = resultText(item).text === "running…";
  const expandable = hasDetails(item, spec);
  const [open, setOpen] = useOpenState(`tool:${item.id}`, failed);
  const [nestedOpen, setNestedOpen] = useOpenState(`subagent:${item.id}`, running);
  const { openInbox, subagentActivity, backgroundTaskControl } = useSessionContext();
  const Icon = ICONS[spec.verb];
  const worker = workerLabel(item.metadata.workerId);
  const reason = failed ? reasonOf(item) : "";
  const liveSubagentCount = spec.verb === "subagent" && subagentActivity?.parentItemId === item.id ? subagentActivity.events : 0;
  // The tally of a subagent that has not ended comes from its own item, so parallel subagents each keep theirs.
  const tallyCount = Math.max(nestedItems.length, liveSubagentCount, spec.verb === "subagent" ? item.metadata.stepCount : 0);
  const marked = subagent && running && !spec.warning;
  const canControlTask = Boolean(backgroundTaskControl) && running && !spec.action;

  const line = (
    <TraceLine status={failed ? "error" : running ? "running" : undefined} className={spec.warning ? "text-status-warning" : undefined}>
      <TraceIcon>{marked ? <Spinner size="sm" /> : <Icon strokeWidth={1.5} />}</TraceIcon>
      <TraceTitle className="flex items-center gap-sm">
        <span className="shrink-0 text-body">{spec.label}</span>
        <RowObject spec={spec} diff={spec.verb === "edited" || spec.verb === "created" ? displayView(item).text : ""} />
      </TraceTitle>
      <DiffStat added={spec.added} removed={spec.removed} />
      {worker ? <Chip readOnly label={worker.label} title={worker.title} /> : null}
      {tallyCount > 0 && status === null ? (
        <Badge variant="neutral" data-part="subagent-tally">
          {tallyCount} {tallyCount === 1 ? "step" : "steps"}
        </Badge>
      ) : null}
      {result.text && !spec.warning ? (
        <TraceDescription className={cn("text-small", result.danger && "text-status-danger")} data-part="row-result">
          {result.text}
        </TraceDescription>
      ) : null}
    </TraceLine>
  );

  // The controls share the title line and sit outside the trigger, so they never toggle the row and an open
  // card below them keeps the whole row width.
  const header = (
    <div className="flex min-h-[var(--row-height)] min-w-0 items-center justify-between gap-sm" data-part="tool-row-header">
      {expandable ? <TraceCollapsibleTrigger>{line}</TraceCollapsibleTrigger> : line}
      {spec.action ? (
        <Button size="xs" variant="ghost" onClick={openInbox}>
          {spec.action}
        </Button>
      ) : null}
      {canControlTask ? <TaskControls item={item} canBackground={subagentPhase(item) !== "background"} /> : null}
    </div>
  );

  return (
    <div
      data-part="tool-row"
      data-verb={spec.verb}
      data-state={failed ? "failed" : spec.warning ? "waiting" : "ok"}
      data-step-running={marked ? "true" : undefined}
      className={cn(
        "flex min-w-0 flex-col rounded-md",
        failed && "bg-danger-soft px-sm py-xs",
        spec.warning && "bg-tone-warning-bg px-sm py-xs",
        // The margins cancel the padding, so the row's text stays on the column of the finished rows around it.
        marked &&
          "-mx-sm -my-xs bg-selected-wash px-sm py-xs shadow-[inset_2px_0_0_var(--action)] transition-colors duration-500 data-[flash=true]:bg-[color-mix(in_srgb,var(--fg)_22%,transparent)]",
      )}
    >
      {expandable ? (
        <TraceCollapsible open={open} onOpenChange={setOpen} className="min-w-0">
          {header}
          <TraceCollapsibleContent>
            {reason ? <p className="m-0 mb-xs text-small text-status-danger">{reason}</p> : null}
            <ToolDetails item={item} spec={spec} />
          </TraceCollapsibleContent>
        </TraceCollapsible>
      ) : (
        header
      )}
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
