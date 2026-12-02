import { describe, expect, it } from "vitest";
import { isSubmitKey } from "./PromptComposer";

const key = (over: Partial<{ key: string; shiftKey: boolean; keyCode: number; isComposing: boolean }> = {}) => ({
  key: "Enter",
  shiftKey: false,
  keyCode: 13,
  nativeEvent: { isComposing: over.isComposing ?? false },
  ...Object.fromEntries(Object.entries(over).filter(([k]) => k !== "isComposing")),
});

describe("prompt composer Enter", () => {
  it("sends on Enter", () => {
    expect(isSubmitKey(key())).toBe(true);
  });
  it("adds a line on Shift+Enter", () => {
    expect(isSubmitKey(key({ shiftKey: true }))).toBe(false);
  });
  it("sends nothing while an IME composes, by isComposing or by keyCode 229 (Telex, IBus)", () => {
    expect(isSubmitKey(key({ isComposing: true }))).toBe(false);
    expect(isSubmitKey(key({ keyCode: 229 }))).toBe(false);
  });
  it("ignores other keys", () => {
    expect(isSubmitKey(key({ key: "a" }))).toBe(false);
  });
});
