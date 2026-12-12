import { describe, expect, it } from "vitest";
import { createSlotShortcutRegistry, isReservedGlobalKey, matchesKeys, RESERVED_GLOBAL_KEYS } from "./shortcuts";

function key(init: Partial<KeyboardEvent> & { key: string }, target: unknown = { tagName: "DIV" }): KeyboardEvent {
  return { metaKey: false, ctrlKey: false, shiftKey: false, altKey: false, isComposing: false, target, ...init } as unknown as KeyboardEvent;
}

describe("matchesKeys", () => {
  it("treats mod as Ctrl or Cmd and requires unnamed modifiers up", () => {
    expect(matchesKeys(key({ key: "k", ctrlKey: true }), "mod+k")).toBe(true);
    expect(matchesKeys(key({ key: "K", metaKey: true }), "mod+k")).toBe(true);
    expect(matchesKeys(key({ key: "k", ctrlKey: true, shiftKey: true }), "mod+k")).toBe(false);
    expect(matchesKeys(key({ key: "k" }), "mod+k")).toBe(false);
    expect(matchesKeys(key({ key: "Enter", shiftKey: true }), "shift+enter")).toBe(true);
    expect(matchesKeys(key({ key: "Escape" }), "escape")).toBe(true);
  });
});

describe("matchesKeys with ctrl and alt", () => {
  it("takes ctrl as the Control key alone, not Cmd", () => {
    expect(matchesKeys(key({ key: "-", ctrlKey: true }), "ctrl+-")).toBe(true);
    expect(matchesKeys(key({ key: "-", metaKey: true }), "ctrl+-")).toBe(false);
    expect(matchesKeys(key({ key: "_", ctrlKey: true, shiftKey: true }), "ctrl+shift+_")).toBe(true);
    expect(matchesKeys(key({ key: "-", ctrlKey: true, shiftKey: true }), "ctrl+-")).toBe(false);
  });

  it("matches the arrow keys with alt", () => {
    expect(matchesKeys(key({ key: "ArrowLeft", altKey: true }), "alt+arrowleft")).toBe(true);
    expect(matchesKeys(key({ key: "ArrowLeft" }), "alt+arrowleft")).toBe(false);
    expect(matchesKeys(key({ key: "ArrowRight", altKey: true, ctrlKey: true }), "alt+arrowright")).toBe(false);
  });
});

describe("slot shortcut registry", () => {
  const setup = () => {
    const registry = createSlotShortcutRegistry();
    const calls: string[] = [];
    registry.register("a", { keys: "mod+k", handler: () => calls.push("a"), options: {} });
    registry.register("b", { keys: "mod+k", handler: () => calls.push("b"), options: {} });
    registry.register("a", { keys: "mod+j", handler: () => calls.push("a-input"), options: { inTextInput: true } });
    return { registry, calls };
  };
  const ctx = { activeSlotId: "a", overlayOpen: false };

  it("fires only the active slot's shortcut", () => {
    const { registry, calls } = setup();
    expect(registry.dispatch(key({ key: "k", ctrlKey: true }), ctx)).toBe(true);
    expect(registry.dispatch(key({ key: "k", ctrlKey: true }), { ...ctx, activeSlotId: "b" })).toBe(true);
    expect(calls).toEqual(["a", "b"]);
  });

  it("does not fire while an overlay is open", () => {
    const { registry, calls } = setup();
    expect(registry.dispatch(key({ key: "k", ctrlKey: true }), { ...ctx, overlayOpen: true })).toBe(false);
    expect(calls).toEqual([]);
  });

  it("does not fire during IME composition", () => {
    const { registry, calls } = setup();
    expect(registry.dispatch(key({ key: "k", ctrlKey: true, isComposing: true }), ctx)).toBe(false);
    expect(calls).toEqual([]);
  });

  it("skips text inputs unless the shortcut opts in", () => {
    const { registry, calls } = setup();
    const input = { tagName: "TEXTAREA" };
    expect(registry.dispatch(key({ key: "k", ctrlKey: true }, input), ctx)).toBe(false);
    expect(registry.dispatch(key({ key: "j", ctrlKey: true }, input), ctx)).toBe(true);
    expect(calls).toEqual(["a-input"]);
  });

  it("unregisters", () => {
    const registry = createSlotShortcutRegistry();
    const calls: string[] = [];
    const off = registry.register("a", { keys: "mod+k", handler: () => calls.push("a"), options: {} });
    off();
    expect(registry.dispatch(key({ key: "k", ctrlKey: true }), ctx)).toBe(false);
  });
});

describe("reserved global keys", () => {
  it("refuses to register a key the frame owns", () => {
    const registry = createSlotShortcutRegistry();
    for (const keys of RESERVED_GLOBAL_KEYS) {
      expect(isReservedGlobalKey(keys.toUpperCase())).toBe(true);
      expect(() => registry.register("a", { keys, handler: () => undefined, options: {} })).toThrow(/reserved/);
    }
    expect(RESERVED_GLOBAL_KEYS).toContain("mod+p");
    expect(() => registry.register("a", { keys: "mod+k", handler: () => undefined, options: {} })).not.toThrow();
  });
});
