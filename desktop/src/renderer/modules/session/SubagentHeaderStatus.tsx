import { AlertCircle, CheckCircle2, Circle, Square, SquareSlash } from "lucide-react";
import type { ReactNode } from "react";
import { cn, IconButton, Spinner, Tooltip } from "../../../kit";
import type { SubagentPhase } from "./transcript/subagentModel";

const ACTIVE: ReadonlySet<SubagentPhase> = new Set(["running", "background"]);

/** Stop is offered for a run that still works, when the vendor can stop tasks and the run has a task to stop. */
export function canStopRun(phase: SubagentPhase, taskId: string, backgroundTaskControl: boolean): boolean {
  return ACTIVE.has(phase) && backgroundTaskControl && taskId !== "";
}

/** The words a status icon carries for assistive technology and its tooltip. */
export function statusLabel(phase: SubagentPhase): string {
  switch (phase) {
    case "running":
      return "Running";
    case "background":
      return "In background";
    case "finished":
      return "Finished";
    case "failed":
      return "Failed";
    case "stopped":
      return "Stopped";
    case "ended":
      return "Ended";
  }
}

function StatusGlyph({ phase }: { readonly phase: SubagentPhase }): ReactNode {
  const base = "size-[var(--icon-sm)] shrink-0";
  switch (phase) {
    case "running":
    case "background":
      return <Spinner size="xs" label={statusLabel(phase)} />;
    case "finished":
      return <CheckCircle2 className={cn(base, "text-status-success")} strokeWidth={1.75} aria-hidden />;
    case "failed":
      return <AlertCircle className={cn(base, "text-status-danger")} strokeWidth={1.75} aria-hidden />;
    case "stopped":
      return <SquareSlash className={cn(base, "text-icon-muted")} strokeWidth={1.75} aria-hidden />;
    case "ended":
      return <Circle className={cn(base, "text-icon-muted")} strokeWidth={1.75} aria-hidden />;
  }
}

/**
 * The end of the detail header: a Stop button while the run works and can be stopped, else a status icon with no
 * text (the label is its tooltip and accessible name).
 */
export function SubagentHeaderStatus({
  phase,
  canStop,
  stopping,
  onStop,
}: {
  readonly phase: SubagentPhase;
  readonly canStop: boolean;
  readonly stopping: boolean;
  readonly onStop: () => void;
}) {
  if (canStop) {
    return (
      <Tooltip content="Stop subagent" side="bottom" align="end">
        <IconButton
          label="Stop subagent"
          title=""
          size="sm"
          variant="ghost"
          data-part="subagent-stop"
          disabled={stopping}
          onClick={onStop}
          icon={<Square className="size-[var(--icon-sm)] fill-current" strokeWidth={1.75} aria-hidden />}
        />
      </Tooltip>
    );
  }
  const label = statusLabel(phase);
  return (
    <Tooltip content={label} side="bottom" align="end">
      <span
        role="img"
        aria-label={label}
        data-part="subagent-status"
        data-phase={phase}
        className="inline-flex size-[var(--control-sm)] shrink-0 items-center justify-center"
      >
        <StatusGlyph phase={phase} />
      </span>
    </Tooltip>
  );
}
