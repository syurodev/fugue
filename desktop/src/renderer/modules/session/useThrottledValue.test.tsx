// @vitest-environment happy-dom
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useThrottledValue } from "./useThrottledValue";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const mounted: Array<{ root: Root; host: HTMLElement }> = [];
beforeEach(() => vi.useFakeTimers({ now: 10_000_000 }));
afterEach(() => {
  for (const { root, host } of mounted.splice(0)) {
    act(() => root.unmount());
    host.remove();
  }
  vi.useRealTimers();
});

function mount(node: Parameters<Root["render"]>[0]) {
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  act(() => root.render(node));
  mounted.push({ root, host });
  return { host, root };
}

function Probe({ value }: { value: string }) {
  return createElement("span", { "data-testid": "v" }, useThrottledValue(value, 1000));
}
const shown = (host: HTMLElement) => host.querySelector('[data-testid="v"]')?.textContent;

describe("useThrottledValue", () => {
  it("shows a change after a quiet spell at once, then holds later ones until the interval ends, on the last value", () => {
    const { host, root } = mount(createElement(Probe, { value: "a" }));
    expect(shown(host)).toBe("a");
    act(() => root.render(createElement(Probe, { value: "b" })));
    expect(shown(host)).toBe("b");
    act(() => root.render(createElement(Probe, { value: "c" })));
    act(() => vi.advanceTimersByTime(300));
    act(() => root.render(createElement(Probe, { value: "d" })));
    expect(shown(host)).toBe("b");
    act(() => vi.advanceTimersByTime(600));
    expect(shown(host)).toBe("b");
    act(() => vi.advanceTimersByTime(100));
    expect(shown(host)).toBe("d");
  });

  it("lets a second change through once the interval has passed", () => {
    const { host, root } = mount(createElement(Probe, { value: "a" }));
    act(() => root.render(createElement(Probe, { value: "b" })));
    act(() => vi.advanceTimersByTime(1500));
    act(() => root.render(createElement(Probe, { value: "c" })));
    expect(shown(host)).toBe("c");
  });

  it("leaves no timer behind when it unmounts with a value pending", () => {
    const { root } = mount(createElement(Probe, { value: "a" }));
    act(() => root.render(createElement(Probe, { value: "b" })));
    act(() => root.render(createElement(Probe, { value: "c" })));
    expect(vi.getTimerCount()).toBe(1);
    act(() => root.unmount());
    expect(vi.getTimerCount()).toBe(0);
    act(() => vi.advanceTimersByTime(2000));
    mounted.pop();
  });
});
