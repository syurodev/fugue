import { Inbox } from "lucide-react";
import type { SlotModule } from "../../slot";
import { InboxSlot } from "./InboxSlot";

export const inboxModule: SlotModule = {
  kind: "inbox",
  label: "Inbox",
  icon: Inbox,
  Slot: InboxSlot,
};
