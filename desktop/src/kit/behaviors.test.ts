import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it, vi } from "vitest";
import { guardBusyDialogOpenChange } from "./Dialog";
import { secretInputSecurityProps, shouldBlockSecretClipboard, shouldSubmitTextFieldEnter } from "./TextField";

const KIT_DIR = path.dirname(fileURLToPath(import.meta.url));
const RENDERER_MAIN = path.resolve(KIT_DIR, "../renderer/main.tsx");

describe("TextField secret security and IME guards (§6.8)", () => {
  it("applies autocomplete/spellcheck/autocorrect/autocapitalize hardening only to secret fields", () => {
    expect(secretInputSecurityProps("secret")).toEqual({
      autoComplete: "off",
      spellCheck: false,
      autoCorrect: "off",
      autoCapitalize: "off",
    });
    expect(secretInputSecurityProps("text")).toBeUndefined();
    expect(secretInputSecurityProps("search")).toBeUndefined();
    expect(secretInputSecurityProps("number")).toBeUndefined();
  });

  it("blocks copy and cut only while secret field is masked", () => {
    expect(shouldBlockSecretClipboard("secret", false)).toBe(true);
    expect(shouldBlockSecretClipboard("secret", true)).toBe(false);
    expect(shouldBlockSecretClipboard("text", false)).toBe(false);
    expect(shouldBlockSecretClipboard("search", false)).toBe(false);
  });

  it("guards Enter submit against active IME composition", () => {
    expect(shouldSubmitTextFieldEnter("Enter", true, true)).toBe(false);
    expect(shouldSubmitTextFieldEnter("Enter", false, true)).toBe(true);
    expect(shouldSubmitTextFieldEnter("Enter", false, false)).toBe(false);
    expect(shouldSubmitTextFieldEnter("Escape", false, true)).toBe(false);
  });
});

describe("Dialog busy dismissal guard (§6.17)", () => {
  it("cancels dismissal and suppresses onOpenChange while busy", () => {
    const cancel = vi.fn();
    const onOpenChange = vi.fn();

    guardBusyDialogOpenChange(true, false, cancel, onOpenChange);
    expect(cancel).toHaveBeenCalledTimes(1);
    expect(onOpenChange).not.toHaveBeenCalled();

    guardBusyDialogOpenChange(true, true, cancel, onOpenChange);
    expect(cancel).toHaveBeenCalledTimes(1);
    expect(onOpenChange).toHaveBeenCalledWith(true);
  });

  it("forwards close normally when not busy", () => {
    const cancel = vi.fn();
    const onOpenChange = vi.fn();

    guardBusyDialogOpenChange(false, false, cancel, onOpenChange);
    expect(cancel).not.toHaveBeenCalled();
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });
});

describe("Renderer bundle hygiene", () => {
  it("lazy-loads KitShowcase so production startup excludes showcase code", () => {
    const mainSrc = fs.readFileSync(RENDERER_MAIN, "utf8");
    expect(mainSrc).not.toMatch(/^import\s+.*KitShowcase.*from\s+["']\.\/KitShowcase["']/m);
    expect(mainSrc).toContain('import("./KitShowcase")');
    expect(mainSrc).toContain("lazy(");
    expect(mainSrc).toContain("Suspense");
  });
});
