import { Trace, TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceLine, TraceTitle } from "../../../../../kit";
import type { TranscriptItemVM } from "../../../../data";
import { useOpenState } from "../../viewStore";
import { currentStep, type GroupEntry, groupEntries, groupRunning, workedLabel } from "../turnModel";
import { ToolRow } from "./ToolRow";

function Summary({ entry }: { readonly entry: Extract<GroupEntry, { type: "summary" }> }) {
  const [open, setOpen] = useOpenState(`sum:${entry.key}`, false);
  return (
    <TraceCollapsible open={open} onOpenChange={setOpen} data-part="tool-summary">
      <TraceCollapsibleTrigger>
        <TraceLine>
          <TraceTitle className="text-body">{entry.label}</TraceTitle>
        </TraceLine>
      </TraceCollapsibleTrigger>
      <TraceCollapsibleContent className="flex flex-col gap-xs">
        {entry.items.map((item) => (
          <ToolRow key={item.id} item={item} />
        ))}
      </TraceCollapsibleContent>
    </TraceCollapsible>
  );
}

/**
 * The work of one turn under one line (Trace recipe). A running group shows the current step and is
 * open; a finished one reads "Worked for 19s" and is closed. What the user opened or closed stays.
 */
export function WorkGroup({ groupKey, items }: { readonly groupKey: string; readonly items: readonly TranscriptItemVM[] }) {
  const running = groupRunning(items);
  const [open, setOpen] = useOpenState(groupKey, running);
  return (
    <Trace data-part="work-group" data-running={running ? "true" : "false"}>
      <TraceCollapsible open={open} onOpenChange={setOpen}>
        <TraceCollapsibleTrigger>
          <TraceLine status={running ? "running" : undefined}>
            <TraceTitle className="text-small">{running ? currentStep(items) : workedLabel(items)}</TraceTitle>
          </TraceLine>
        </TraceCollapsibleTrigger>
        <TraceCollapsibleContent className="flex flex-col gap-xs">
          {groupEntries(items).map((entry) =>
            entry.type === "item" ? <ToolRow key={entry.key} item={entry.item} /> : <Summary key={entry.key} entry={entry} />,
          )}
        </TraceCollapsibleContent>
      </TraceCollapsible>
    </Trace>
  );
}
