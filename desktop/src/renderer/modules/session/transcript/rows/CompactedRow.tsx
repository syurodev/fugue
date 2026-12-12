import { Shrink, TriangleAlert } from "lucide-react";
import { useEffect, useState } from "react";
import {
  Trace,
  TraceCollapsible,
  TraceCollapsibleContent,
  TraceCollapsibleTrigger,
  TraceDescription,
  TraceIcon,
  TraceLine,
  TraceTitle,
} from "../../../../../kit";
import type { TranscriptItemVM } from "../../../../data";
import { useOpenState } from "../../viewStore";
import { compactingElapsed, compactionPhase, summarizeCompacted } from "../compactedModel";
import { OutputBlock, useFullText } from "./OutputBlock";

/** The clock of a running compaction, re-read each second; it stops once the row is not running. */
function useNow(active: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!active) return;
    const id = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(id);
  }, [active]);
  return now;
}

/**
 * A context compaction as one quiet info row: "Context compacted (27459 tokens before)". Opening the row shows the
 * summary the CLI wrote, as plain text in a code block like a tool's output, because it is untrusted vendor text.
 */
export function CompactedRow({ item }: { readonly item: TranscriptItemVM }) {
  const phase = compactionPhase(item);
  const now = useNow(phase === "running");
  const compacted = summarizeCompacted(item);
  const full = useFullText(item);
  const fullText = full.text === undefined ? undefined : summarizeCompacted({ ...item, view: { ...item.view, text: full.text } }).body;
  const body = fullText ?? compacted.body;
  const [open, setOpen] = useOpenState(`compacted:${item.id}`, false);

  if (phase === "running" || phase === "failed") {
    const elapsed = phase === "running" ? compactingElapsed(item, now) : "";
    return (
      <div data-part="compacted-row" data-phase={phase} className="flex min-h-[var(--row-height)] min-w-0 flex-col justify-center">
        <Trace>
          <TraceLine status={phase === "running" ? "running" : "error"}>
            <TraceIcon>{phase === "running" ? <Shrink strokeWidth={1.5} /> : <TriangleAlert strokeWidth={1.5} />}</TraceIcon>
            <TraceTitle className="truncate text-body">{phase === "running" ? "Compacting context…" : "Compaction did not finish"}</TraceTitle>
            {elapsed === "" ? null : <TraceDescription className="tabular-nums">{elapsed}</TraceDescription>}
          </TraceLine>
        </Trace>
      </div>
    );
  }

  const line = (
    <TraceLine>
      <TraceIcon>
        <Shrink strokeWidth={1.5} />
      </TraceIcon>
      <TraceTitle className="truncate text-body">{compacted.title}</TraceTitle>
    </TraceLine>
  );

  return (
    <div data-part="compacted-row" data-phase="done" className="flex min-h-[var(--row-height)] min-w-0 flex-col justify-center">
      <Trace>
        {body === "" ? (
          line
        ) : (
          <TraceCollapsible open={open} onOpenChange={setOpen} className="min-w-0">
            <TraceCollapsibleTrigger>{line}</TraceCollapsibleTrigger>
            <TraceCollapsibleContent>
              <div className="flex min-w-0 flex-col gap-sm py-xs">
                <OutputBlock code={body} label="summary" language="text" />
                {full.offer}
              </div>
            </TraceCollapsibleContent>
          </TraceCollapsible>
        )}
      </Trace>
    </div>
  );
}
