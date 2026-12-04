import { Shrink } from "lucide-react";
import { Trace, TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceIcon, TraceLine, TraceTitle } from "../../../../../kit";
import type { TranscriptItemVM } from "../../../../data";
import { useOpenState } from "../../viewStore";
import { summarizeCompacted } from "../compactedModel";
import { OutputBlock, useFullText } from "./OutputBlock";

/**
 * A context compaction as one quiet info row: "Context compacted (27459 tokens before)". Opening the row shows the
 * summary the CLI wrote, as plain text in a code block like a tool's output, because it is untrusted vendor text.
 */
export function CompactedRow({ item }: { readonly item: TranscriptItemVM }) {
  const compacted = summarizeCompacted(item);
  const full = useFullText(item);
  const fullText = full.text === undefined ? undefined : summarizeCompacted({ ...item, view: { ...item.view, text: full.text } }).body;
  const body = fullText ?? compacted.body;
  const [open, setOpen] = useOpenState(`compacted:${item.id}`, false);

  const line = (
    <TraceLine>
      <TraceIcon>
        <Shrink strokeWidth={1.5} />
      </TraceIcon>
      <TraceTitle className="truncate text-body">{compacted.title}</TraceTitle>
    </TraceLine>
  );

  return (
    <div data-part="compacted-row" className="flex min-h-[var(--row-height)] min-w-0 flex-col justify-center">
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
