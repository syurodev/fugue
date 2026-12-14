import { ArrowDownToLine, CircleAlert } from "lucide-react";
import { useMemo } from "react";
import { Badge, Button, Spinner, Tooltip } from "../../../kit";
import { type NowBarModel, nowBar, type SubagentRun } from "./transcript/subagentSlotModel";
import { useThrottledValue } from "./useThrottledValue";

/** The announced text changes at most this often, so a fast subagent does not flood a screen reader. */
const NOW_BAR_INTERVAL_MS = 1000;

const sameText = (a: NowBarModel, b: NowBarModel): boolean =>
  a.mode === b.mode && a.warning === b.warning && a.label === b.label && a.object === b.object && a.more === b.more && a.tooltip === b.tooltip;

/**
 * The step a running subagent is on, pinned between the detail header and its content: a spinner, the verb and
 * object of the step on one truncated line (the whole command in a tooltip, also on keyboard focus), and
 * `+N running` when steps run in parallel. A step that waits for the user takes the warning tone. Only the text is
 * throttled; `Jump to step` follows the live model, and `onJump` is offered only where the row can be scrolled to.
 */
export function SubagentNowBar({ model, onJump }: { readonly model: NowBarModel; readonly onJump?: () => void }) {
  const shown = useThrottledValue(model, NOW_BAR_INTERVAL_MS, sameText);
  const warning = shown.warning;
  return (
    // The same gutter as the header, so the two end together; the cards below run about a scrollbar wider (overlay scrollbar).
    <div
      className="@container mx-auto w-full max-w-[760px] shrink-0 overflow-y-hidden px-4 pt-sm [scrollbar-gutter:stable]"
      data-part="subagent-now-bar"
      data-mode={shown.mode}
    >
      <div className="border-b border-border-subtle pb-sm">
        <div
          className={`flex min-h-8 min-w-0 items-center gap-sm overflow-hidden rounded-xl border py-xs pr-xs pl-md ${warning ? "border-border-subtle bg-tone-warning-bg" : "border-border-subtle bg-surface-raised/60"}`}
        >
          {warning ? (
            <CircleAlert aria-hidden strokeWidth={1.75} className="size-[var(--icon-sm)] shrink-0 text-status-warning" />
          ) : (
            <Spinner size="sm" className="text-fg-muted" />
          )}
          <Tooltip content={<span className="line-clamp-10 max-w-[420px] whitespace-pre-wrap break-all">{shown.tooltip}</span>} side="bottom" align="start">
            {/* biome-ignore lint/a11y/noNoninteractiveTabindex: the tooltip carries the whole command, and only a focusable trigger shows it on the keyboard */}
            <span tabIndex={0} className="kit-focus-ring flex min-w-0 flex-1 rounded-sm" data-part="now-text">
              <span role="status" aria-live="polite" className="flex min-w-0 flex-1 items-baseline gap-xs text-small">
                <span className={warning ? "max-w-[55%] shrink-0 truncate text-status-warning" : "max-w-[55%] shrink-0 truncate text-fg-muted"}>
                  {shown.label}
                </span>
                {shown.object ? (
                  <>
                    {" "}
                    <span className="min-w-0 flex-1 truncate font-mono text-code-small text-fg">{shown.object}</span>
                  </>
                ) : null}
              </span>
            </span>
          </Tooltip>
          {shown.more > 0 ? (
            <span data-part="now-more" className="min-w-0 shrink-[2] truncate">
              <Badge variant="neutral">+{shown.more} running</Badge>
            </span>
          ) : null}
          {onJump && model.mode === "step" ? (
            <Tooltip content="Jump to step" side="bottom" align="end">
              <Button
                size="xs"
                variant="ghost"
                onClick={onJump}
                aria-label="Jump to step"
                data-part="now-jump"
                icon={<ArrowDownToLine className="size-[var(--icon-xs)]" strokeWidth={1.75} aria-hidden />}
                className="shrink-0"
              >
                <span className="hidden @md:inline">Jump to step</span>
              </Button>
            </Tooltip>
          ) : null}
        </div>
      </div>
    </div>
  );
}

/** The Now bar of a run: nothing once the run has ended. */
export function RunNowBar({ run, onJump }: { readonly run: SubagentRun; readonly onJump?: () => void }) {
  const model = useMemo(() => nowBar(run), [run]);
  return model ? <SubagentNowBar model={model} onJump={onJump} /> : null;
}
