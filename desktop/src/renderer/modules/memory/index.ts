import { Brain } from "lucide-react";
import type { SlotModule } from "../../slot";
import { MemorySlot } from "./MemorySlot";

export const memoryModule: SlotModule = {
  kind: "memory",
  label: "Memory",
  titleNamesKind: true,
  icon: Brain,
  Slot: MemorySlot,
};
