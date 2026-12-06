// The task hub slot: the grouped list in the main slot, the detail of one item
// in a companion slot (task-hub §8.1). The pane's `itemId` decides which one.

import type { SlotProps } from "../../slot";
import { WorkItemDetail } from "./WorkItemDetail";
import { WorkItemList } from "./WorkItemList";

export function WorkitemsSlot({ pane }: SlotProps) {
  if (pane.itemId !== undefined) {
    return <WorkItemDetail pane={pane} />;
  }
  return <WorkItemList pane={pane} />;
}
