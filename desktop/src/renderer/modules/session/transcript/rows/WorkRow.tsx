import type { TranscriptItemVM } from "../../../../data";
import { isHookNotice } from "../hookModel";
import { HookRow } from "./HookRow";
import { ToolRow } from "./ToolRow";

/** One row of a work group: a hook run reads as a hook row, everything else as a tool row. */
export function WorkRow({ item, nestedItems }: { readonly item: TranscriptItemVM; readonly nestedItems?: readonly TranscriptItemVM[] }) {
  return isHookNotice(item) ? <HookRow item={item} /> : <ToolRow item={item} nestedItems={nestedItems} />;
}
