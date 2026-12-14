// @vitest-environment happy-dom
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { VirtualList } from "./VirtualList";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

// happy-dom has no layout: the scroll metrics of the viewport are injected, and the list's own follow logic reads them.
const mounted: Array<{ root: Root; host: HTMLElement }> = [];
afterEach(() => {
  for (const { root, host } of mounted.splice(0)) {
    act(() => root.unmount());
    host.remove();
  }
});

function mount(props: { items: number[]; followBottom: boolean; onPinnedChange?: (pinned: boolean) => void }) {
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  const render = (items: number[], followBottom: boolean) =>
    act(() =>
      root.render(
        createElement(VirtualList<number>, {
          items,
          followBottom,
          jumpLabel: "Jump to latest",
          ariaLabel: "Log",
          role: "log",
          ariaLive: "off",
          onPinnedChange: props.onPinnedChange,
          renderItem: (n: number) => createElement("p", null, `row ${n}`),
        }),
      ),
    );
  render(props.items, props.followBottom);
  mounted.push({ root, host });
  const viewport = host.querySelector('[data-part="virtual-list-viewport"]') as HTMLElement;
  const scrollTo = (scrollTop: number, scrollHeight: number) => {
    Object.defineProperty(viewport, "clientHeight", { configurable: true, value: 400 });
    Object.defineProperty(viewport, "scrollHeight", { configurable: true, value: scrollHeight });
    Object.defineProperty(viewport, "scrollTop", { configurable: true, writable: true, value: scrollTop });
    act(() => {
      viewport.dispatchEvent(new Event("scroll", { bubbles: true }));
    });
  };
  const jump = () => host.querySelector('[data-part="virtual-list-jump"]') as HTMLButtonElement | null;
  return { host, viewport, render, scrollTo, jump };
}

const rows = (n: number) => Array.from({ length: n }, (_, i) => i);

describe("VirtualList following the tail", () => {
  it("is a log that is not announced", () => {
    const { viewport } = mount({ items: rows(20), followBottom: true });
    expect(viewport.getAttribute("role")).toBe("log");
    expect(viewport.getAttribute("aria-live")).toBe("off");
  });

  it("stays pinned at the bottom as rows arrive, stops after a scroll up, and Jump to latest resumes", () => {
    const pins: boolean[] = [];
    const { render, scrollTo, jump } = mount({ items: rows(20), followBottom: true, onPinnedChange: (p) => pins.push(p) });

    scrollTo(800, 1200);
    expect(jump()).toBeNull();

    // A child arrives: the content grows, the user is still at the bottom.
    render(rows(21), true);
    scrollTo(900, 1300);
    expect(jump()).toBeNull();

    // The user scrolls up: following stops and the button shows.
    scrollTo(300, 1300);
    expect(jump()?.textContent).toBe("Jump to latest");
    expect(pins.at(-1)).toBe(false);

    // More rows arrive while the user reads above: still not following.
    render(rows(25), true);
    expect(jump()).not.toBeNull();

    // The button resumes following and goes away.
    const scrollIntoView = vi.fn();
    Object.defineProperty(HTMLElement.prototype, "scrollTo", { configurable: true, value: scrollIntoView });
    act(() => jump()?.click());
    expect(jump()).toBeNull();
    expect(pins.at(-1)).toBe(true);
  });

  it("shows no button when the list does not follow", () => {
    const { scrollTo, jump } = mount({ items: rows(20), followBottom: false });
    scrollTo(800, 1200);
    scrollTo(300, 1200);
    expect(jump()).toBeNull();
  });
});
