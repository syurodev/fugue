import { Trace, TraceCollapsible, TraceCollapsibleContent, TraceCollapsibleTrigger, TraceDescription, TraceLine, TraceTitle } from "../../../../../kit";
import type { TranscriptItemVM } from "../../../../data";
import { useOpenState } from "../../viewStore";
import { RowEnter } from "../RowEnter";
import { useLiveTokens } from "../SessionContext";
import { subagentGroupLabel, subagentGroupOpenByDefault } from "../subagentTranscriptModel";
import { currentStep, type GroupEntry, groupEntries, groupRunning, workedLabel } from "../turnModel";
import { WorkRow } from "./WorkRow";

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
          <WorkRow key={item.id} item={item} />
        ))}
      </TraceCollapsibleContent>
    </TraceCollapsible>
  );
}

/**
 * The work of one turn under one line (Trace recipe). A running group shows the current step and is
 * open; a finished one reads "Worked for 19s" and is closed. What the user opened or closed stays.
 */
export function WorkGroup({
  groupKey,
  items,
  subagent = false,
}: {
  readonly groupKey: string;
  readonly items: readonly TranscriptItemVM[];
  /** The subagent Transcript view: the header counts failed calls, a failed group opens by itself and a running one stays closed. */
  readonly subagent?: boolean;
}) {
  const running = groupRunning(items);
  const [open, setOpen] = useOpenState(groupKey, subagent ? subagentGroupOpenByDefault(items) : running);
  const tokens = useLiveTokens(groupKey);
  return (
    <Trace data-part="work-group" data-running={running ? "true" : "false"}>
      <TraceCollapsible open={open} onOpenChange={setOpen}>
        <TraceCollapsibleTrigger>
          <TraceLine status={running ? "running" : undefined}>
            <TraceTitle className="text-small">{subagent ? subagentGroupLabel(items) : running ? currentStep(items) : workedLabel(items)}</TraceTitle>
            {tokens ? <TraceDescription className="text-small">{tokens}</TraceDescription> : null}
          </TraceLine>
        </TraceCollapsibleTrigger>
        <TraceCollapsibleContent className="flex flex-col gap-xs">
          {groupEntries(items).map((entry) =>
            entry.type === "item" ? (
              // The group's first item enters with the group itself (TranscriptRowView).
              entry.item.id === items[0]?.id ? (
                <WorkRow key={entry.key} item={entry.item} nestedItems={entry.children} />
              ) : (
                <RowEnter key={entry.key} itemId={entry.item.id}>
                  <WorkRow item={entry.item} nestedItems={entry.children} />
                </RowEnter>
              )
            ) : (
              <Summary key={entry.key} entry={entry} />
            ),
          )}
        </TraceCollapsibleContent>
      </TraceCollapsible>
    </Trace>
  );
}
