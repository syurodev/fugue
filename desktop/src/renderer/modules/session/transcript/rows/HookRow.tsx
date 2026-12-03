import { Webhook } from "lucide-react";
import { cn, TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceDescription, TraceIcon, TraceLine, TraceTitle } from "../../../../../kit";
import type { TranscriptItemVM } from "../../../../data";
import { useOpenState } from "../../viewStore";
import { summarizeHook } from "../hookModel";
import { OutputBlock, useFullText } from "./OutputBlock";

/**
 * A vendor hook run as one quiet row: "Hook SessionStart · startup ✓". A failed hook is the danger tone and
 * shows its exit code. Opening the row shows what the hook printed as plain text, like a tool's output.
 */
export function HookRow({ item }: { readonly item: TranscriptItemVM }) {
  const hook = summarizeHook(item);
  const failed = hook.outcome === "failed";
  const full = useFullText(item);
  const output = full.text ?? hook.output;
  const expandable = output.trim() !== "";
  const [open, setOpen] = useOpenState(`hook:${item.id}`, false);

  const line = (
    <TraceLine status={failed ? "error" : undefined}>
      <TraceIcon>
        <Webhook strokeWidth={1.5} />
      </TraceIcon>
      <TraceTitle className="flex items-center gap-sm">
        <span className="shrink-0 text-body">Hook</span>
        <span className="truncate text-body text-fg">{hook.name}</span>
      </TraceTitle>
      <TraceDescription className={cn("text-small", failed && "text-status-danger")}>
        <span role="img" aria-label={hook.markLabel}>
          {hook.mark}
        </span>
        {hook.failure ? ` ${hook.failure}` : ""}
      </TraceDescription>
    </TraceLine>
  );

  return (
    <div data-part="hook-row" data-state={hook.outcome} className={cn("flex min-w-0 flex-col rounded-md", failed && "bg-danger-soft px-sm py-xs")}>
      <div className="flex min-h-[var(--row-height)] min-w-0 items-center justify-between gap-sm">
        {expandable ? (
          <TraceCollapsible open={open} onOpenChange={setOpen} className="min-w-0">
            <TraceCollapsibleTrigger>{line}</TraceCollapsibleTrigger>
            <TraceCollapsibleContent>
              <div className="flex min-w-0 flex-col gap-sm py-xs">
                {hook.detail ? <p className="m-0 text-small text-fg-muted">{hook.detail}</p> : null}
                <OutputBlock code={output} label="output" language="text" />
                {full.offer}
              </div>
            </TraceCollapsibleContent>
          </TraceCollapsible>
        ) : (
          line
        )}
      </div>
    </div>
  );
}
