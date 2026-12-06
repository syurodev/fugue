import { ListTodo } from "lucide-react";
import type { SlotModule } from "../../slot";
import { WorkitemsSidebar } from "./WorkitemsSidebar";
import { WorkitemsSlot } from "./WorkitemsSlot";

/** The task hub: the work item list and detail (fugue.workitems.v1, task-hub §8.1). */
export const workitemsModule: SlotModule = {
  kind: "workitems",
  label: "Tasks",
  icon: ListTodo,
  Slot: WorkitemsSlot,
  Sidebar: WorkitemsSidebar,
};
