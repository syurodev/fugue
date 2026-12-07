import type { TranscriptItemVM } from "../../../../data";
import { isHookNotice } from "../hookModel";
import { HookRow } from "./HookRow";
import { ReasoningRow } from "./MessageRows";
import { ToolRow } from "./ToolRow";

/** One row of a work group: a thought reads as a thought line, a hook run as a hook row, everything else as a tool row. */
export function WorkRow({ item, nestedItems }: { readonly item: TranscriptItemVM; readonly nestedItems?: readonly TranscriptItemVM[] }) {
  if (item.kind === "reasoning") return <ReasoningRow item={item} />;
  return isHookNotice(item) ? <HookRow item={item} /> : <ToolRow item={item} nestedItems={nestedItems} />;
}
