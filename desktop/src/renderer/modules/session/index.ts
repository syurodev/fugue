import { MessageSquare } from "lucide-react";
import type { SlotModule } from "../../slot";
import { SessionSlot } from "./SessionSlot";

export const sessionModule: SlotModule = {
  kind: "session",
  label: "Session",
  icon: MessageSquare,
  Slot: SessionSlot,
};
