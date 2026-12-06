import { Users } from "lucide-react";
import type { SlotModule } from "../../slot";
import { TasksSlot } from "./TasksSlot";

/** The team board slot (fugue.tasks.v1); the work item task hub is the separate `workitems` kind. */
export const tasksModule: SlotModule = {
  kind: "tasks",
  label: "Teams",
  icon: Users,
  Slot: TasksSlot,
};
