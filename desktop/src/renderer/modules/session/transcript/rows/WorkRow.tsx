import type { TranscriptItemVM } from "../../../../data";
import { isHookNotice } from "../hookModel";
import { HookRow } from "./HookRow";
import { ReasoningRow } from "./MessageRows";
import { ToolRow } from "./ToolRow";

/** One row of a work group: a thought reads as a thought line, a hook run as a hook row, everything else as a tool row. */
export function WorkRow({
  item,
  nestedItems,
  subagent = false,
}: {
  readonly item: TranscriptItemVM;
  readonly nestedItems?: readonly TranscriptItemVM[];
  /** The subagent Events list: a running step is marked. The main transcript never passes it. */
  readonly subagent?: boolean;
}) {
  if (item.kind === "reasoning") return <ReasoningRow item={item} />;
  return isHookNotice(item) ? <HookRow item={item} /> : <ToolRow item={item} nestedItems={nestedItems} subagent={subagent} />;
}
