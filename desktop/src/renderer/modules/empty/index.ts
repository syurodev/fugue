import { SquareDashed } from "lucide-react";
import type { SlotModule } from "../../slot";
import { EmptySlot } from "./EmptySlot";

export const emptyModule: SlotModule = {
  kind: "empty",
  label: "Empty",
  icon: SquareDashed,
  Slot: EmptySlot,
};
