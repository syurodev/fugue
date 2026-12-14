import { describe, expect, it } from "vitest";
import { ANCHOR_SETTLE_ENDED, anchorSettleDeadline, anchorStillSettling, nextFollowBottomState, prependedAbove, shouldShowLatestButton } from "./VirtualList";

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

describe("follow the tail with Jump to latest", () => {
  // viewport 400 high, content grows from 1000 to 1200 as a child arrives.
  it("keeps following at the bottom, stops after a scroll up, and shows the button until it is used", () => {
    let pinned = true;
    // At the bottom of 1000: new content arrives, the scroll position is unchanged and the view stays pinned.
    pinned = nextFollowBottomState(pinned, 600, 600, 400, 1200);
    expect(pinned).toBe(true);
    // The user scrolls up.
    pinned = nextFollowBottomState(pinned, 300, 600, 400, 1200);
    expect(pinned).toBe(false);
    expect(shouldShowLatestButton(true, pinned, 20)).toBe(true);
    // More children arrive while the user reads above: still not following.
    pinned = nextFollowBottomState(pinned, 300, 300, 400, 1500);
    expect(pinned).toBe(false);
    // Jump to latest scrolls to the end: the next scroll event sits at the bottom and follows again.
    pinned = nextFollowBottomState(pinned, 1100, 300, 400, 1500);
    expect(pinned).toBe(true);
    expect(shouldShowLatestButton(true, pinned, 21)).toBe(false);
  });

  it("never shows the button for a list that does not follow (a finished subagent) or has no rows", () => {
    expect(shouldShowLatestButton(false, false, 20)).toBe(false);
    expect(shouldShowLatestButton(true, false, 0)).toBe(false);
  });
});
