// Which screen a window shows before the app frame (FUG-166). Pure: the gate component reads the host
// and feeds this; the vault decides, the client never guesses. Everything but a known `unlocked`
// fails closed, with one exception: a host that stops answering after the frame was opened keeps
// the frame, whose own banners say the connection is down (desktop-app §6).

import type { VaultPhase } from "./data";

export type GateScreen = "loading" | "setup" | "recovery_key" | "unlock" | "failure" | "frame";

export interface GateInput {
  /** The vault status has not been answered yet. */
  readonly loading: boolean;
  /** The vault status could not be read (host unreachable or refused the read). */
  readonly failed: boolean;
  readonly phase: VaultPhase;
  /** This window has seen the vault unlocked since it opened. */
  readonly heldUnlocked: boolean;
  /** A setup returned a recovery key the user has not confirmed yet. */
  readonly recoveryKeyPending: boolean;
}

export function resolveGateScreen(input: GateInput): GateScreen {
  const { loading, failed, phase, heldUnlocked, recoveryKeyPending } = input;
  // The key is shown once, before the frame, even though the vault is already unlocked by then.
  if (recoveryKeyPending) return "recovery_key";
  if (loading) return "loading";
  if (failed) return heldUnlocked ? "frame" : "failure";
  switch (phase) {
    case "unlocked":
      return "frame";
    case "locked":
      return "unlock";
    case "not_configured":
      return "setup";
    case "unknown":
      return "failure";
  }
}
