import { describe, expect, it } from "vitest";
import { parseMenuCommand } from "./menuCommands";

describe("parseMenuCommand", () => {
  it("accepts every known command", () => {
    for (const type of ["new-session", "close-slot", "open-settings", "toggle-sidebar"]) {
      expect(parseMenuCommand({ type })).toEqual({ type });
    }
    expect(parseMenuCommand({ type: "layout-preset", preset: "2x2" })).toEqual({ type: "layout-preset", preset: "2x2" });
  });

  it("drops unknown commands, bad presets and non-objects, and ignores extra fields", () => {
    expect(parseMenuCommand({ type: "rm-rf" })).toBeNull();
    expect(parseMenuCommand({ type: "layout-preset", preset: "9-up" })).toBeNull();
    expect(parseMenuCommand({ type: "layout-preset" })).toBeNull();
    expect(parseMenuCommand(null)).toBeNull();
    expect(parseMenuCommand("new-session")).toBeNull();
    expect(parseMenuCommand({ type: "close-slot", extra: 1 })).toEqual({ type: "close-slot" });
  });
});
