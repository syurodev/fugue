import { describe, expect, it } from "vitest";
import { templateRefs } from "./templateRefs";

describe("template references", () => {
  it("finds each {{name}} with its offsets, allowing spaces inside the braces", () => {
    expect(templateRefs("a{{ base_url }}/{{user.id}}-{{x-y}}")).toEqual([
      { name: "base_url", from: 1, to: 15 },
      { name: "user.id", from: 16, to: 27 },
      { name: "x-y", from: 28, to: 35 },
    ]);
  });

  it("skips what is not a reference: a number first, an empty name, one brace, an unclosed pair", () => {
    expect(templateRefs("{{1a}} {{}} {x} {{open")).toEqual([]);
  });
});
