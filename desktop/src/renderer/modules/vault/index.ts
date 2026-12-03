import { KeyRound } from "lucide-react";
import type { SlotModule } from "../../slot";
import { VaultSlot } from "./VaultSlot";

export { RecoveryKeyPanel } from "./RecoveryKeyPanel";
export { replaceRecoveryKey } from "./recoveryKey";
// The startup gate (VaultStartupGate) shows these before the app frame; it reuses the forms of the Vault slot.
export { VaultSetupForm, VaultUnlockForm } from "./VaultGate";

export const vaultModule: SlotModule = {
  kind: "vault",
  label: "Vault",
  icon: KeyRound,
  Slot: VaultSlot,
};
