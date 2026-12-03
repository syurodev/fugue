import { Code } from "@connectrpc/connect";
import { describe, expect, it, vi } from "vitest";
import { hostError } from "../../testing/fakeHost";
import { type AppStateActions, REVISION_CONFLICT_CODE, type SavedWindowVM } from "./appStateActions";
import { claimWindow, createWindowLayoutStore, LAYOUT_SAVE_DELAY_MS, MAX_SAVED_WINDOWS, type WindowLocks } from "./windowLayout";

const saved = (windowId: string, updatedAtMs: number, layout = `layout-${windowId}`, revision = 1n): SavedWindowVM => ({
  windowId,
  revision,
  layout,
  updatedAtMs,
});

/** A Web Locks stand-in: a name held is unavailable to the next `ifAvailable` request. */
function fakeLocks(held: string[] = []): WindowLocks & { readonly held: Set<string> } {
  const names = new Set(held);
  return {
    held: names,
    request(name, _options, callback) {
      if (names.has(name)) return Promise.resolve(callback(null));
      names.add(name);
      return Promise.resolve(callback({}));
    },
  };
}

describe("claiming a window's record", () => {
  it("takes the most recently saved record", async () => {
    const claim = await claimWindow([saved("a", 1), saved("b", 3), saved("c", 2)], fakeLocks(), () => "new");
    expect(claim).toMatchObject({ windowId: "b", layout: "layout-b", revision: 1n });
  });

  it("skips a record another open window holds, so two windows never share one", async () => {
    const locks = fakeLocks(["fugue-window-b"]);
    const first = await claimWindow([saved("a", 1), saved("b", 3)], locks, () => "new");
    expect(first.windowId).toBe("a");
    const second = await claimWindow([saved("a", 1), saved("b", 3)], locks, () => "new-id");
    expect(second).toEqual({ windowId: "new-id", layout: null, revision: 0n });
  });

  it("starts a new record when none is saved, and holds it", async () => {
    const locks = fakeLocks();
    expect(await claimWindow([], locks, () => "fresh")).toEqual({ windowId: "fresh", layout: null, revision: 0n });
    expect(locks.held.has("fugue-window-fresh")).toBe(true);
  });

  it("runs without saving when the host holds the most windows and every one is open", async () => {
    const records = Array.from({ length: MAX_SAVED_WINDOWS }, (_v, i) => saved(`w${i}`, i));
    const locks = fakeLocks(records.map((r) => `fugue-window-${r.windowId}`));
    expect(await claimWindow(records, locks, () => "new")).toEqual({ windowId: null, layout: null, revision: 0n });
  });

  it("works without Web Locks: the most recent record", async () => {
    expect((await claimWindow([saved("a", 1), saved("b", 2)], undefined, () => "new")).windowId).toBe("b");
  });
});

function timers() {
  let pending: (() => void) | null = null;
  let cleared = 0;
  return {
    setTimer: (cb: () => void) => {
      pending = cb;
      return cb;
    },
    clearTimer: () => {
      pending = null;
      cleared++;
    },
    fire: () => {
      const cb = pending;
      pending = null;
      cb?.();
    },
    isArmed: () => pending !== null,
    cleared: () => cleared,
  };
}

function fakeActions(windows: SavedWindowVM[] = []) {
  const puts: { windowId: string; expected: bigint; layout: string }[] = [];
  const actions: AppStateActions = {
    listWindows: vi.fn(async () => windows),
    putWindow: vi.fn(async (windowId, expected, layout) => {
      puts.push({ windowId, expected, layout });
      return expected + 1n;
    }),
  };
  return { actions, puts };
}

describe("window layout store", () => {
  it("loads the layout of the claimed record", async () => {
    const { actions } = fakeActions([saved("a", 1, '{"schema_version":1}')]);
    const store = createWindowLayoutStore({ actions, locks: fakeLocks() });
    expect(await store.load()).toMatchObject({ windowId: "a", layout: '{"schema_version":1}' });
    expect(await store.load()).toMatchObject({ windowId: "a" });
    expect(actions.listWindows).toHaveBeenCalledTimes(1);
  });

  it("holds the newest layout, so a frame that mounts again starts from it (FUG-166)", async () => {
    const { actions } = fakeActions([saved("a", 1, "old", 4n)]);
    const store = createWindowLayoutStore({ actions, locks: fakeLocks(), setTimer: timers().setTimer, clearTimer: timers().clearTimer });
    expect(store.held()).toBeNull();
    await store.load();
    expect(store.held()).toBe("old");
    store.save("newer");
    expect(store.held()).toBe("newer");
  });

  it("writes once after the pause, with only the last layout", async () => {
    const t = timers();
    const { actions, puts } = fakeActions([saved("a", 1, "old", 4n)]);
    const store = createWindowLayoutStore({ actions, locks: fakeLocks(), setTimer: t.setTimer, clearTimer: t.clearTimer, delayMs: LAYOUT_SAVE_DELAY_MS });
    await store.load();
    store.save("v1");
    store.save("v2");
    store.save("v3");
    expect(puts).toHaveLength(0);
    expect(t.cleared()).toBe(2);
    t.fire();
    await store.flush();
    expect(puts).toEqual([{ windowId: "a", expected: 4n, layout: "v3" }]);
  });

  it("uses the debounce delay it was given", async () => {
    const delays: number[] = [];
    const { actions } = fakeActions([saved("a", 1)]);
    const store = createWindowLayoutStore({
      actions,
      locks: fakeLocks(),
      delayMs: 500,
      setTimer: (_cb, ms) => {
        delays.push(ms);
        return 1;
      },
      clearTimer: () => undefined,
    });
    store.save("x");
    expect(delays).toEqual([500]);
  });

  it("chains the revision from one write to the next", async () => {
    const t = timers();
    const { actions, puts } = fakeActions([saved("a", 1, "old", 4n)]);
    const store = createWindowLayoutStore({ actions, locks: fakeLocks(), setTimer: t.setTimer, clearTimer: t.clearTimer });
    store.save("one");
    t.fire();
    await store.flush();
    store.save("two");
    t.fire();
    await store.flush();
    expect(puts.map((p) => [p.layout, p.expected])).toEqual([
      ["one", 4n],
      ["two", 5n],
    ]);
  });

  it("does not write a layout equal to the one the record holds", async () => {
    const t = timers();
    const { actions, puts } = fakeActions([saved("a", 1, "same")]);
    const store = createWindowLayoutStore({ actions, locks: fakeLocks(), setTimer: t.setTimer, clearTimer: t.clearTimer });
    await store.load();
    store.save("same");
    t.fire();
    await store.flush();
    expect(puts).toHaveLength(0);
  });

  it("flush writes a waiting layout now", async () => {
    const t = timers();
    const { actions, puts } = fakeActions([saved("a", 1, "old")]);
    const store = createWindowLayoutStore({ actions, locks: fakeLocks(), setTimer: t.setTimer, clearTimer: t.clearTimer });
    store.save("closing");
    await store.flush();
    expect(t.isArmed()).toBe(false);
    expect(puts.map((p) => p.layout)).toEqual(["closing"]);
  });

  it("creates the record on the first save of a new window", async () => {
    const t = timers();
    const { actions, puts } = fakeActions([]);
    const store = createWindowLayoutStore({ actions, locks: fakeLocks(), newId: () => "uuid-1", setTimer: t.setTimer, clearTimer: t.clearTimer });
    store.save("first");
    await store.flush();
    expect(puts).toEqual([{ windowId: "uuid-1", expected: 0n, layout: "first" }]);
  });

  it("reads the revision again and retries once after a revision conflict", async () => {
    const t = timers();
    const windows = [saved("a", 1, "old", 4n)];
    const puts: bigint[] = [];
    const actions: AppStateActions = {
      listWindows: vi.fn(async () => windows),
      putWindow: vi.fn(async (_id, expected) => {
        puts.push(expected);
        if (expected === 4n) throw hostError("changed", Code.Aborted, REVISION_CONFLICT_CODE);
        return expected + 1n;
      }),
    };
    const errors: unknown[] = [];
    const store = createWindowLayoutStore({ actions, locks: fakeLocks(), onError: (e) => errors.push(e), setTimer: t.setTimer, clearTimer: t.clearTimer });
    await store.load();
    // Another writer moved the record to revision 9 after this window read it.
    windows[0] = saved("a", 2, "moved", 9n);
    store.save("mine");
    await store.flush();
    expect(puts).toEqual([4n, 9n]);
    expect(errors).toEqual([]);
  });

  it("does not retry an error that is not a revision conflict", async () => {
    const t = timers();
    const puts: bigint[] = [];
    const actions: AppStateActions = {
      listWindows: async () => [saved("a", 1, "old", 4n)],
      putWindow: async (_id, expected) => {
        puts.push(expected);
        throw hostError("too large", Code.InvalidArgument, "appstate.too_large");
      },
    };
    const errors: unknown[] = [];
    const store = createWindowLayoutStore({ actions, locks: fakeLocks(), onError: (e) => errors.push(e), setTimer: t.setTimer, clearTimer: t.clearTimer });
    store.save("x");
    await store.flush();
    expect(puts).toEqual([4n]);
    expect(errors).toHaveLength(1);
  });

  it("reports a failed write and tries the next layout", async () => {
    const t = timers();
    let fail = true;
    const actions: AppStateActions = {
      listWindows: async () => [saved("a", 1, "old", 1n)],
      putWindow: async (_id, expected) => {
        if (fail) throw new Error("host down");
        return expected + 1n;
      },
    };
    const errors: unknown[] = [];
    const store = createWindowLayoutStore({ actions, locks: fakeLocks(), onError: (e) => errors.push(e), setTimer: t.setTimer, clearTimer: t.clearTimer });
    store.save("one");
    await store.flush();
    expect(errors).toHaveLength(1);
    fail = false;
    store.save("two");
    await store.flush();
    expect(errors).toHaveLength(1);
  });

  it("writes nothing when the window has no record to write", async () => {
    const t = timers();
    const records = Array.from({ length: MAX_SAVED_WINDOWS }, (_v, i) => saved(`w${i}`, i));
    const { actions, puts } = fakeActions(records);
    const store = createWindowLayoutStore({
      actions,
      locks: fakeLocks(records.map((r) => `fugue-window-${r.windowId}`)),
      setTimer: t.setTimer,
      clearTimer: t.clearTimer,
    });
    store.save("x");
    await store.flush();
    expect(puts).toHaveLength(0);
  });

  it("writes nothing after dispose", async () => {
    const t = timers();
    const { actions, puts } = fakeActions([saved("a", 1)]);
    const store = createWindowLayoutStore({ actions, locks: fakeLocks(), setTimer: t.setTimer, clearTimer: t.clearTimer });
    store.save("x");
    store.dispose();
    await store.flush();
    expect(puts).toHaveLength(0);
  });
});
