import { describe, expect, it } from "vitest";
import { ANCHOR_SETTLE_ENDED, anchorSettleDeadline, anchorStillSettling, prependedAbove } from "./VirtualList";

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

  it("re-applies an anchor request inside its settle window, and never after the window or after Latest ends it", () => {
    const seen = 10_000;
    const until = anchorSettleDeadline(seen);
    expect(anchorStillSettling(until, seen)).toBe(true);
    expect(anchorStillSettling(until, seen + 599)).toBe(true);
    expect(anchorStillSettling(until, seen + 601)).toBe(false);
    // scrollToBottom (and wheel, pointer, key, touch) store the ended deadline: even a size change right
    // after, inside the original window, must not scroll back to the anchor.
    expect(anchorStillSettling(ANCHOR_SETTLE_ENDED, seen)).toBe(false);
    expect(anchorStillSettling(ANCHOR_SETTLE_ENDED, seen + 1)).toBe(false);
  });
});
