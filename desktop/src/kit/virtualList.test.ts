import { describe, expect, it } from "vitest";
import { prependedAbove } from "./VirtualList";

describe("virtual list anchoring", () => {
  it("recognizes items added above the first one, and nothing else", () => {
    expect(prependedAbove("b", "a", 3, 5)).toBe(true);
    // Appended items keep the first key.
    expect(prependedAbove("a", "a", 3, 5)).toBe(false);
    // A replaced list that did not grow is a reset, not a prepend.
    expect(prependedAbove("b", "a", 3, 3)).toBe(false);
    // The first render has no earlier key.
    expect(prependedAbove(undefined, "a", 0, 5)).toBe(false);
  });
});
