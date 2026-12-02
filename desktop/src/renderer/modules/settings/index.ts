import { Settings } from "lucide-react";
import type { SlotModule } from "../../slot";
import { SettingsSlot } from "./SettingsSlot";

export const settingsModule: SlotModule = {
  kind: "settings",
  label: "Settings",
  icon: Settings,
  Slot: SettingsSlot,
};
