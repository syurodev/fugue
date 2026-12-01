import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it, vi } from "vitest";
import { cn } from "@/kit/cn";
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

  it("configures shadcn components.json and @/* path alias targeting src/kit", () => {
    const componentsJson = JSON.parse(fs.readFileSync(path.resolve(KIT_DIR, "../../components.json"), "utf8")) as {
      style: string;
      rsc: boolean;
      tsx: boolean;
      iconLibrary: string;
      tailwind: { css: string; cssVariables: boolean };
      aliases: Record<string, string>;
    };
    expect(componentsJson.style).toBe("base-nova");
    expect(componentsJson.rsc).toBe(false);
    expect(componentsJson.tsx).toBe(true);
    expect(componentsJson.iconLibrary).toBe("lucide");
    expect(componentsJson.tailwind.css).toBe("src/kit/tokens.css");
    expect(componentsJson.tailwind.cssVariables).toBe(true);
    expect(componentsJson.aliases.ui).toBe("@/kit");
    expect(componentsJson.aliases.utils).toBe("@/kit/cn");
    expect(componentsJson.aliases.components).toBe("@/kit");
    expect(cn("a", false, "b")).toBe("a b");
  });
});
