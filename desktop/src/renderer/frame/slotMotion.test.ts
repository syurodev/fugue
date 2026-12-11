import { afterEach, describe, expect, it, vi } from "vitest";
import { prefersReducedMotion, runSlotGridTransition, slotViewTransitionName } from "./slotMotion";

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("slotViewTransitionName", () => {
  it("derives a unique CSS ident per pane id", () => {
    expect(slotViewTransitionName("slot-1")).toBe("fugue-slot-slot-1");
    expect(slotViewTransitionName("slot-12")).toBe("fugue-slot-slot-12");
    expect(slotViewTransitionName("slot-1")).not.toBe(slotViewTransitionName("slot-2"));
  });
});

describe("prefersReducedMotion", () => {
  it("is false without a window", () => {
    expect(prefersReducedMotion()).toBe(false);
  });

  it("follows the prefers-reduced-motion media query", () => {
    vi.stubGlobal("window", { matchMedia: () => ({ matches: true }) });
    expect(prefersReducedMotion()).toBe(true);
  });
});

describe("runSlotGridTransition", () => {
  it("runs the update synchronously when the document has no startViewTransition", () => {
    let ran = false;
    runSlotGridTransition(() => {
      ran = true;
    });
    expect(ran).toBe(true);
  });

  it("runs the update synchronously under prefers-reduced-motion", () => {
    vi.stubGlobal("window", { matchMedia: () => ({ matches: true }) });

    const start = vi.fn();
    const doc = { startViewTransition: start } as unknown as Document;
    let ran = false;
    runSlotGridTransition(() => {
      ran = true;
    }, doc);
    expect(ran).toBe(true);
    expect(start).not.toHaveBeenCalled();
  });

  it("flushes the update inside the transition's update callback", () => {
    const updateCbs: (() => void)[] = [];
    const start = vi.fn((cb: () => void) => {
      updateCbs.push(cb);
      return { finished: Promise.resolve(), ready: Promise.resolve() };
    });
    const doc = { startViewTransition: start } as unknown as Document;

    let ran = false;
    runSlotGridTransition(() => {
      ran = true;
    }, doc);

    // The old capture must happen before the update mutates the DOM, so the update waits inside
    // the transition's callback instead of running synchronously.
    expect(start).toHaveBeenCalledTimes(1);
    expect(ran).toBe(false);

    updateCbs[0]?.();
    expect(ran).toBe(true);
  });

  it("still runs the update when starting the transition throws", () => {
    const doc = {
      startViewTransition: () => {
        throw new Error("no transition");
      },
    } as unknown as Document;

    let ran = false;
    runSlotGridTransition(() => {
      ran = true;
    }, doc);
    expect(ran).toBe(true);
  });

  it("skips the transition on the next pointer press and detaches its listener afterwards", async () => {
    const listeners = new Map<string, EventListener>();
    const view = {
      addEventListener: (type: string, listener: EventListener) => listeners.set(type, listener),
      removeEventListener: (type: string) => listeners.delete(type),
    };
    const skipTransition = vi.fn();
    const finishers: ((value: unknown) => void)[] = [];
    const transition = {
      skipTransition,
      ready: Promise.resolve(),
      finished: new Promise<unknown>((resolve) => {
        finishers.push(resolve);
      }),
    };
    const doc = { defaultView: view, startViewTransition: () => transition } as unknown as Document;

    runSlotGridTransition(() => undefined, doc);

    const skip = listeners.get("pointerdown");
    expect(skip).toBeTypeOf("function");
    expect(skipTransition).not.toHaveBeenCalled();

    skip?.(new Event("pointerdown"));
    expect(skipTransition).toHaveBeenCalledTimes(1);

    finishers[0]?.(undefined);
    await Promise.resolve();
    expect(listeners.has("pointerdown")).toBe(false);
  });

  it("handles the rejection of `ready` when a later transition skips this one", async () => {
    const unhandled: unknown[] = [];
    const onUnhandled = (reason: unknown) => unhandled.push(reason);
    process.on("unhandledRejection", onUnhandled);
    const transition = { skipTransition: vi.fn(), ready: Promise.reject(new Error("skipped")), finished: Promise.resolve() };
    const doc = { startViewTransition: () => transition } as unknown as Document;
    runSlotGridTransition(() => undefined, doc);
    await new Promise((resolve) => setImmediate(resolve));
    process.off("unhandledRejection", onUnhandled);
    expect(unhandled).toEqual([]);
  });
});
