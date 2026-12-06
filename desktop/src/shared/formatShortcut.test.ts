import { describe, expect, it } from "vitest";
import { formatShortcut } from "./formatShortcut";

describe("formatShortcut", () => {
  it("uses symbols on macOS in Apple's modifier order", () => {
    expect(formatShortcut("darwin", { mod: true, key: "b" })).toBe("⌘B");
    expect(formatShortcut("darwin", { mod: true, shift: true, key: "N" })).toBe("⇧⌘N");
    expect(formatShortcut("darwin", { mod: true, alt: true, shift: true, key: "x" })).toBe("⌥⇧⌘X");
    expect(formatShortcut("darwin", { mod: true, shift: true, key: "Enter" })).toBe("⇧⌘↵");
    expect(formatShortcut("darwin", { mod: true, key: "," })).toBe("⌘,");
  });

  it.each(["linux", "win32", "other"] as const)("spells modifiers out on %s", (platform) => {
    expect(formatShortcut(platform, { mod: true, key: "b" })).toBe("Ctrl+B");
    expect(formatShortcut(platform, { mod: true, shift: true, key: "N" })).toBe("Ctrl+Shift+N");
    expect(formatShortcut(platform, { mod: true, alt: true, shift: true, key: "x" })).toBe("Ctrl+Alt+Shift+X");
    expect(formatShortcut(platform, { mod: true, shift: true, key: "Enter" })).toBe("Ctrl+Shift+Enter");
    expect(formatShortcut(platform, { mod: true, key: "," })).toBe("Ctrl+,");
  });
});
