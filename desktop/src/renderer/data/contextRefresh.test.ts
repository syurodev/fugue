import { describe, expect, it, vi } from "vitest";
import { type ContextSignals, contextRefreshReason, createRefreshCoalescer } from "./contextRefresh";

const sig = (over: Partial<ContextSignals> = {}): ContextSignals => ({ state: "ready", model: "claude-sonnet-4-6", compactions: 0, ...over });

describe("contextRefreshReason", () => {
  it("refreshes once when a turn ends", () => {
    expect(contextRefreshReason(sig({ state: "running" }), sig({ state: "ready" }))).toBe("turn-end");
    expect(contextRefreshReason(sig({ state: "awaiting_approval" }), sig({ state: "ready" }))).toBe("turn-end");
  });

  it("never refreshes while a turn runs, or between running and awaiting approval", () => {
    expect(contextRefreshReason(sig({ state: "running" }), sig({ state: "running" }))).toBeUndefined();
    expect(contextRefreshReason(sig({ state: "running" }), sig({ state: "awaiting_approval" }))).toBeUndefined();
    expect(contextRefreshReason(sig({ state: "ready" }), sig({ state: "running" }))).toBeUndefined();
  });

  it("does not refresh for the first signals or an unknown state", () => {
    expect(contextRefreshReason(undefined, sig({ state: "ready" }))).toBeUndefined();
    expect(contextRefreshReason(sig({ state: "running" }), sig({ state: "" }))).toBeUndefined();
  });

  it("refreshes after a compaction and after a model switch", () => {
    expect(contextRefreshReason(sig(), sig({ compactions: 1 }))).toBe("compaction");
    expect(contextRefreshReason(sig(), sig({ model: "claude-opus-4-7" }))).toBe("model");
    expect(contextRefreshReason(sig({ model: "" }), sig({ model: "claude-opus-4-7" }))).toBeUndefined();
  });
});

describe("createRefreshCoalescer", () => {
  it("runs one read for a burst while one is in flight, and again after it settles", async () => {
    let finish: () => void = () => undefined;
    const read = vi.fn(() => new Promise<void>((resolve) => (finish = resolve)));
    const request = createRefreshCoalescer(read);
    request();
    request();
    request();
    expect(read).toHaveBeenCalledTimes(1);
    finish();
    await Promise.resolve();
    await Promise.resolve();
    request();
    expect(read).toHaveBeenCalledTimes(2);
  });

  it("survives a failed read", async () => {
    const read = vi.fn(() => Promise.reject(new Error("vendor down")));
    const request = createRefreshCoalescer(read);
    request();
    await new Promise((r) => setTimeout(r, 0));
    request();
    expect(read).toHaveBeenCalledTimes(2);
  });
});
