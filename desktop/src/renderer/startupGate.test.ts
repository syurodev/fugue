import { describe, expect, it } from "vitest";
import { type GateInput, resolveGateScreen } from "./startupGate";

const base: GateInput = { loading: false, failed: false, phase: "unlocked", heldUnlocked: false, recoveryKeyPending: false };
const screen = (over: Partial<GateInput>) => resolveGateScreen({ ...base, ...over });

describe("resolveGateScreen (FUG-166)", () => {
  it("waits for the first answer without opening the frame", () => {
    expect(screen({ loading: true, phase: "unknown" })).toBe("loading");
  });

  it("shows the unlock screen while the vault is locked", () => {
    expect(screen({ phase: "locked" })).toBe("unlock");
  });

  it("shows the setup form while the vault is not created", () => {
    expect(screen({ phase: "not_configured" })).toBe("setup");
  });

  it("opens the frame only when the host says unlocked", () => {
    expect(screen({ phase: "unlocked" })).toBe("frame");
  });

  it("goes back to the unlock screen when the vault locks while the frame is open", () => {
    expect(screen({ phase: "unlocked", heldUnlocked: true })).toBe("frame");
    expect(screen({ phase: "locked", heldUnlocked: true })).toBe("unlock");
  });

  it("holds the frame back until the recovery key is confirmed, although the vault is already unlocked", () => {
    expect(screen({ phase: "unlocked", recoveryKeyPending: true })).toBe("recovery_key");
    expect(screen({ phase: "unlocked", recoveryKeyPending: false })).toBe("frame");
  });

  it("fails closed on a read that failed or a state it does not know", () => {
    expect(screen({ failed: true, phase: "unknown" })).toBe("failure");
    expect(screen({ phase: "unknown" })).toBe("failure");
    expect(screen({ phase: "unknown", heldUnlocked: true })).toBe("failure");
  });

  it("keeps an open frame when the host stops answering after the unlock", () => {
    expect(screen({ failed: true, phase: "unknown", heldUnlocked: true })).toBe("frame");
  });
});
