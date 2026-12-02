import { KeyRound } from "lucide-react";
import type { SlotModule } from "../../slot";
import { VaultSlot } from "./VaultSlot";

export const vaultModule: SlotModule = {
  kind: "vault",
  label: "Vault",
  icon: KeyRound,
  Slot: VaultSlot,
};
