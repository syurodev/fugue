import { Bot, MessageSquare } from "lucide-react";
import type { SlotModule } from "../../slot";
import { SessionSlot } from "./SessionSlot";
import { SubagentsSlot } from "./SubagentsSlot";

export const sessionModule: SlotModule = {
  kind: "session",
  label: "Session",
  icon: MessageSquare,
  Slot: SessionSlot,
};

export const subagentsModule: SlotModule = {
  kind: "subagents",
  label: "Subagents",
  icon: Bot,
  Slot: SubagentsSlot,
};
