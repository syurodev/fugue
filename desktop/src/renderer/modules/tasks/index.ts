import { ListTodo } from "lucide-react";
import type { SlotModule } from "../../slot";
import { TasksSlot } from "./TasksSlot";

export const tasksModule: SlotModule = {
  kind: "tasks",
  label: "Tasks",
  icon: ListTodo,
  Slot: TasksSlot,
};
