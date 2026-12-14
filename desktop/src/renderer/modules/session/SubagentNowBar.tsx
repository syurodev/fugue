import { useMemo } from "react";
import { Badge, Button, Spinner, Tooltip } from "../../../kit";
import { type NowBarModel, nowBar, type SubagentRun } from "./transcript/subagentSlotModel";
import { useThrottledValue } from "./useThrottledValue";

/** The status text changes at most this often, so a fast subagent does not flood a screen reader. */
export const NOW_BAR_INTERVAL_MS = 1000;

const sameBar = (a: NowBarModel, b: NowBarModel): boolean => a.mode === b.mode && a.label === b.label && a.object === b.object && a.more === b.more;

/**
 * The step a running subagent is on, pinned between the detail header and its content: a spinner, the verb and
 * object of the newest running step on one truncated line (the whole text in a tooltip), and `+N running` when
 * steps run in parallel. `onJump` is offered only where the running row can be scrolled to.
 */
export function SubagentNowBar({ model, onJump }: { readonly model: NowBarModel; readonly onJump?: () => void }) {
  const shown = useThrottledValue(model, NOW_BAR_INTERVAL_MS, sameBar);
  return (
    // Same gutter as the header and the content, so the three line up.
    <div
      className="mx-auto w-full max-w-[760px] shrink-0 overflow-y-hidden px-4 py-sm [scrollbar-gutter:stable]"
      data-part="subagent-now-bar"
      data-mode={shown.mode}
    >
      <div className="flex min-h-8 items-center gap-sm rounded-xl border border-border-subtle bg-surface-raised/60 py-xs pr-xs pl-md">
        <Spinner size="sm" className="text-fg-muted" />
        <Tooltip content={<span className="break-all">{shown.mode === "step" ? stepLine(shown) : shown.label}</span>} side="bottom" align="start">
          <span role="status" aria-live="polite" className="flex min-w-0 flex-1 items-baseline gap-xs text-small" data-part="now-text">
            <span className={shown.mode === "step" ? "shrink-0 text-fg-muted" : "truncate text-fg-muted"}>{shown.label}</span>
            {shown.object ? <span className="min-w-0 truncate font-mono text-code-small text-fg">{shown.object}</span> : null}
          </span>
        </Tooltip>
        {shown.more > 0 ? (
          <span data-part="now-more" className="shrink-0">
            <Badge variant="neutral">+{shown.more} running</Badge>
          </span>
        ) : null}
        {onJump && shown.mode === "step" ? (
          <Button size="xs" variant="ghost" onClick={onJump} data-part="now-jump" className="shrink-0">
            Jump to step
          </Button>
        ) : null}
      </div>
    </div>
  );
}

function stepLine(m: NowBarModel): string {
  return m.object ? `${m.label} ${m.object}` : m.label;
}

/** The Now bar of a run: nothing once the run has ended. */
export function RunNowBar({ run, onJump }: { readonly run: SubagentRun; readonly onJump?: () => void }) {
  const model = useMemo(() => nowBar(run), [run]);
  return model ? <SubagentNowBar model={model} onJump={onJump} /> : null;
}
