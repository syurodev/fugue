import { describe, expect, it } from "vitest";
import { createEnterQueue, createRowEnterController, ENTER_MAX_WAITING, ENTER_STAGGER_MS, ENTER_WINDOW_MS } from "./rowEnterModel";

const SHOWN = { visible: true, reducedMotion: false };

describe("enter queue", () => {
  it("starts rows that arrive together 60 ms apart, in order", () => {
    const q = createEnterQueue();
    expect([0, 1, 2, 3].map(() => q.admit(1000))).toEqual([0, 60, 120, 180]);
  });

  it("lets at most 6 rows wait and shows the rest at once", () => {
    const q = createEnterQueue();
    const delays = Array.from({ length: 10 }, () => q.admit(0));
    expect(delays).toEqual([0, 60, 120, 180, 240, 300, 360, undefined, undefined, undefined]);
    expect(delays.filter((d) => d !== undefined && d > 0)).toHaveLength(ENTER_MAX_WAITING);
  });

  it("frees places as time passes and starts the next arrival after the queue", () => {
    const q = createEnterQueue();
    for (let i = 0; i < 4; i++) q.admit(0); // next free start: 240
    expect(q.admit(100)).toBe(140);
    expect(q.admit(1000)).toBe(0);
  });

  it("does not let an instant row push the queue back", () => {
    const q = createEnterQueue();
    for (let i = 0; i < 7; i++) q.admit(0);
    expect(q.admit(0)).toBeUndefined();
    expect(q.admit(60)).toBe(ENTER_STAGGER_MS * ENTER_MAX_WAITING);
  });
});

describe("row enter controller", () => {
  const started = () => {
    const c = createRowEnterController();
    c.baseline(["h1", "h2"]);
    return c;
  };

  it("never animates history, even when a live event names the same id", () => {
    const c = started();
    c.observe(["h1"], 0);
    expect(c.claim("h1", 0, SHOWN)).toBeUndefined();
    expect(c.claim("h2", 0, SHOWN)).toBeUndefined();
  });

  it("animates nothing before the first page has been taken as the baseline", () => {
    const c = createRowEnterController();
    c.observe(["a"], 0);
    expect(c.hasBaseline).toBe(false);
    c.baseline(["a"]);
    expect(c.claim("a", 0, SHOWN)).toBeUndefined();
  });

  it("animates a live id once, in claim order", () => {
    const c = started();
    c.observe(["a", "b", "c"], 10);
    expect(c.claim("a", 10, SHOWN)).toBe(0);
    expect(c.claim("b", 10, SHOWN)).toBe(60);
    expect(c.claim("c", 10, SHOWN)).toBe(120);
    expect(c.claim("a", 10, SHOWN)).toBeUndefined();
  });

  it("does not replay for a provisional item that becomes durable or changes revision", () => {
    const c = started();
    c.observe(["a"], 0);
    expect(c.claim("a", 0, SHOWN)).toBe(0);
    // The same id comes again in the live list (durable swap, revision change): seen, not pending.
    c.observe(["a"], 100);
    expect(c.claim("a", 100, SHOWN)).toBeUndefined();
  });

  it("shows rows outside the visible area, in a collapsed group, and with reduced motion at once", () => {
    const c = started();
    c.observe(["a", "b", "c"], 0);
    expect(c.claim("a", 0, { visible: false, reducedMotion: false })).toBeUndefined();
    expect(c.claim("b", 0, { visible: true, reducedMotion: true })).toBeUndefined();
    // Skipped rows take no place in the queue.
    expect(c.claim("c", 0, SHOWN)).toBe(0);
  });

  it("does not animate a row the list mounts long after it arrived", () => {
    const c = started();
    c.observe(["a"], 0);
    expect(c.claim("a", ENTER_WINDOW_MS + 1, SHOWN)).toBeUndefined();
  });

  it("drops a pending arrival nobody mounted once its window has passed", () => {
    const c = started();
    c.observe(["a", "b"], 0);
    c.observe([], ENTER_WINDOW_MS + 1);
    expect(c.claim("a", ENTER_WINDOW_MS + 1, SHOWN)).toBeUndefined();
    c.observe(["b", "c"], ENTER_WINDOW_MS + 2);
    expect(c.claim("c", ENTER_WINDOW_MS + 2, SHOWN)).toBe(0);
  });
});
