import { describe, expect, it } from "vitest";
import { cn } from "./cn";

describe("cn", () => {
  it("joins truthy class names and ignores falsy values", () => {
    expect(cn("a", false, null, undefined, "", "b")).toBe("a b");
    expect(cn(["px-md", ["py-xs", false && "hidden"]])).toBe("px-md py-xs");
    expect(cn({ "text-fg": true, "text-fg-muted": false })).toBe("text-fg");
  });

  it("merges kit typography tokens without confusing them with text colors", () => {
    expect(cn("text-small", "text-prose")).toBe("text-prose");
    expect(cn("text-base", "text-code-small")).toBe("text-code-small");
    expect(cn("text-small", "text-fg")).toBe("text-small text-fg");
    expect(cn("text-fg", "text-small")).toBe("text-fg text-small");
    expect(cn("text-fg", "text-fg-muted")).toBe("text-fg-muted");
    expect(cn("text-prose", "text-action", "text-fg")).toBe("text-prose text-fg");
  });

  it("merges kit spacing, radius, shadow, and layer tokens", () => {
    expect(cn("px-4", "px-md")).toBe("px-md");
    expect(cn("px-md", "px-lg")).toBe("px-lg");
    expect(cn("p-0", "px-md")).toBe("p-0 px-md");
    expect(cn("gap-2", "gap-md")).toBe("gap-md");
    expect(cn("rounded-sm", "rounded-island")).toBe("rounded-island");
    expect(cn("rounded-island", "rounded-full")).toBe("rounded-full");
    expect(cn("shadow-sm", "shadow-float")).toBe("shadow-float");
    expect(cn("z-sticky", "z-popup")).toBe("z-popup");
    expect(cn("border-border", "border-border-subtle")).toBe("border-border-subtle");
  });
});
