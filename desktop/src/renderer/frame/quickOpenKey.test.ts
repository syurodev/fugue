import { describe, expect, it } from "vitest";
import { isQuickOpenKey } from "./quickOpenKey";

const key = (init: Partial<Parameters<typeof isQuickOpenKey>[0]>) => ({ key: "p", metaKey: false, ctrlKey: false, shiftKey: false, altKey: false, ...init });

describe("isQuickOpenKey", () => {
  it("is Cmd+P only on macOS, so Ctrl+P stays free for the editor", () => {
    expect(isQuickOpenKey(key({ metaKey: true }), "darwin")).toBe(true);
    expect(isQuickOpenKey(key({ ctrlKey: true }), "darwin")).toBe(false);
  });

  it("is Ctrl+P on Linux and Windows", () => {
    expect(isQuickOpenKey(key({ ctrlKey: true }), "linux")).toBe(true);
    expect(isQuickOpenKey(key({ ctrlKey: true, key: "P" }), "win32")).toBe(true);
    expect(isQuickOpenKey(key({ metaKey: true }), "linux")).toBe(false);
  });

  it("ignores other modifiers and keys", () => {
    expect(isQuickOpenKey(key({ ctrlKey: true, shiftKey: true }), "linux")).toBe(false);
    expect(isQuickOpenKey(key({ ctrlKey: true, altKey: true }), "linux")).toBe(false);
    expect(isQuickOpenKey(key({ ctrlKey: true, key: "o" }), "linux")).toBe(false);
  });
});
