import { describe, expect, it } from "vitest";
import { extractClipboardFiles, hasDraggedFiles, isSubmitKey } from "./PromptComposer";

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

describe("prompt composer drag and paste helpers", () => {
  it("extracts only file items from clipboard data", () => {
    const img = new File(["png"], "shot.png", { type: "image/png" });
    const items = [
      { kind: "string", getAsFile: () => null },
      { kind: "file", getAsFile: () => img },
    ] as unknown as DataTransferItemList;
    expect(extractClipboardFiles({ items })).toEqual([img]);
    expect(extractClipboardFiles(null)).toEqual([]);
  });

  it("detects dragged files via DataTransfer types", () => {
    expect(hasDraggedFiles({ types: ["text/plain", "Files"] })).toBe(true);
    expect(hasDraggedFiles({ types: ["text/plain"] })).toBe(false);
    expect(hasDraggedFiles(null)).toBe(false);
  });
});
