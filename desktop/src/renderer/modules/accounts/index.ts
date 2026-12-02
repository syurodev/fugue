import { CircleUser } from "lucide-react";
import type { SlotModule } from "../../slot";
import { AccountsSlot } from "./AccountsSlot";

export const accountsModule: SlotModule = {
  kind: "accounts",
  label: "Accounts",
  icon: CircleUser,
  Slot: AccountsSlot,
};
