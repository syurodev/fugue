import { beforeEach, describe, expect, it } from "vitest";
import { useViewStore } from "./viewStore";

describe("useViewStore", () => {
  beforeEach(() => {
    useViewStore.setState({ open: {}, drafts: {}, jumps: {}, jumpSeq: 0 });
  });

  it("consumes a matching jump request and keeps future nonces strictly increasing", () => {
    const store = useViewStore.getState();
    store.requestJump("s1", "item-1");
    const first = useViewStore.getState().jumps.s1;
    expect(first).toEqual({ itemId: "item-1", nonce: 1 });
    if (!first) return;

    // A stale nonce must not clear a newer request.
    store.consumeJump("s1", 99);
    expect(useViewStore.getState().jumps.s1).toEqual(first);

    store.consumeJump("s1", first.nonce);
    expect(useViewStore.getState().jumps.s1).toBeUndefined();

    // Requesting again after consumption allocates a fresh, higher nonce.
    store.requestJump("s1", "item-1");
    expect(useViewStore.getState().jumps.s1).toEqual({ itemId: "item-1", nonce: 2 });
  });

  it("opens a previously collapsed work group when setOpen(key, true) is called", () => {
    const store = useViewStore.getState();
    store.setOpen("work:1", false);
    expect(useViewStore.getState().open["work:1"]).toBe(false);

    store.setOpen("work:1", true);
    expect(useViewStore.getState().open["work:1"]).toBe(true);
  });
});
