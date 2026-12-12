import { Server } from "lucide-react";
import type { SlotModule } from "../../slot";
import { SshSlot } from "./SshSlot";

export { SshConfigPicker, type SshConfigPickerProps } from "./SshConfigPicker";

export const sshModule: SlotModule = {
  kind: "ssh",
  label: "SSH",
  titleNamesKind: true,
  icon: Server,
  Slot: SshSlot,
};
