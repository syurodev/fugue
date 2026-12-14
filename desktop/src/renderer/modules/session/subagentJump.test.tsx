// @vitest-environment happy-dom
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { jumpToRunningStep, useRunningStepJump } from "./subagentJump";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const scroll = vi.fn();

function list(...rows: Array<{ id: string; state?: string; running?: boolean }>): HTMLDivElement {
  const root = document.createElement("div");
  for (const r of rows) {
    const el = document.createElement("div");
    el.id = r.id;
    el.setAttribute("data-part", "tool-row");
    el.setAttribute("data-state", r.state ?? "ok");
    if (r.running !== false) el.setAttribute("data-step-running", "true");
    root.append(el);
  }
  document.body.append(root);
  return root;
}

beforeEach(() => {
  vi.useFakeTimers();
  scroll.mockReset();
  Element.prototype.scrollIntoView = scroll;
  globalThis.matchMedia = ((q: string) => ({ matches: false, media: q })) as unknown as typeof matchMedia;
});
afterEach(() => {
  document.body.innerHTML = "";
  vi.useRealTimers();
});

describe("jumpToRunningStep", () => {
  it("scrolls to the newest running row and flashes it, then lets go", () => {
    const root = list({ id: "a" }, { id: "b" });
    expect(jumpToRunningStep(root)).toBe(true);
    const newest = root.querySelector("#b") as HTMLElement;
    expect(scroll.mock.instances[0]).toBe(newest);
    expect(scroll).toHaveBeenCalledWith({ block: "center", behavior: "smooth" });
    expect(newest.getAttribute("data-flash")).toBe("true");
    act(() => vi.advanceTimersByTime(1300));
    expect(newest.hasAttribute("data-flash")).toBe(false);
  });

  it("prefers a step that waits for the user over a newer running one", () => {
    const root = list({ id: "w", state: "waiting" }, { id: "b" });
    jumpToRunningStep(root);
    expect(scroll.mock.instances[0]).toBe(root.querySelector("#w"));
  });

  it("restarts the flash on a second click instead of letting the first timer end it early", () => {
    const flashes = new Map();
    const root = list({ id: "a" });
    const row = root.querySelector("#a") as HTMLElement;
    jumpToRunningStep(root, flashes);
    act(() => vi.advanceTimersByTime(800));
    jumpToRunningStep(root, flashes);
    act(() => vi.advanceTimersByTime(800));
    expect(row.getAttribute("data-flash")).toBe("true");
    expect(vi.getTimerCount()).toBe(1);
    act(() => vi.advanceTimersByTime(500));
    expect(row.hasAttribute("data-flash")).toBe(false);
    expect(flashes.size).toBe(0);
  });

  it("under reduced motion scrolls instantly and does not flash", () => {
    globalThis.matchMedia = ((q: string) => ({ matches: true, media: q })) as unknown as typeof matchMedia;
    const root = list({ id: "a" });
    expect(jumpToRunningStep(root)).toBe(true);
    expect(scroll).toHaveBeenCalledWith({ block: "center", behavior: "auto" });
    expect(root.querySelector("[data-flash]")).toBeNull();
  });

  it("does nothing when no step runs", () => {
    expect(jumpToRunningStep(list({ id: "a", running: false }))).toBe(false);
    expect(jumpToRunningStep(null)).toBe(false);
    expect(scroll).not.toHaveBeenCalled();
  });
});

const probe: { list: HTMLDivElement | null; jump: () => void } = { list: null, jump: () => {} };
function Probe() {
  const h = useRunningStepJump();
  h.eventsRef.current = probe.list;
  probe.jump = h.jump;
  return null;
}

describe("useRunningStepJump", () => {
  it("cancels a pending flash when the list goes away", () => {
    probe.list = list({ id: "a" });
    const row = probe.list.querySelector("#a") as HTMLElement;
    const r: Root = createRoot(document.createElement("div"));
    act(() => r.render(createElement(Probe)));
    act(() => probe.jump());
    expect(row.getAttribute("data-flash")).toBe("true");
    expect(vi.getTimerCount()).toBe(1);
    act(() => r.unmount());
    expect(vi.getTimerCount()).toBe(0);
    expect(row.hasAttribute("data-flash")).toBe(false);
  });
});
