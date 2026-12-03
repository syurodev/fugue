import { describe, expect, it } from "vitest";
import { replaceRecoveryKey } from "./recoveryKey";

const key = () => new TextEncoder().encode("PREVIEW-RECOVERY-KEY");

describe("replaceRecoveryKey (FUG-166)", () => {
  it("zeroes the held key when it is dismissed", () => {
    const held = key();
    expect(replaceRecoveryKey(held, null)).toBeNull();
    expect(held.every((b) => b === 0)).toBe(true);
  });

  it("zeroes the held key when a second setup replaces it, and keeps the new one", () => {
    const first = key();
    const second = key();
    expect(replaceRecoveryKey(first, second)).toBe(second);
    expect(first.every((b) => b === 0)).toBe(true);
    expect(second.some((b) => b !== 0)).toBe(true);
  });

  it("does not zero a key that is set again unchanged, and accepts nothing held", () => {
    const held = key();
    expect(replaceRecoveryKey(held, held)).toBe(held);
    expect(held.some((b) => b !== 0)).toBe(true);
    expect(replaceRecoveryKey(null, held)).toBe(held);
  });
});
