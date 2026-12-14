// @vitest-environment happy-dom
import { act, createElement, type ReactNode } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SlotResizeHandle } from "./SlotResizeHandle";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const mounted: Array<{ root: Root; host: HTMLElement }> = [];
beforeEach(() => {
  // happy-dom lays nothing out: a pane's size is the number on its data-size.
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    const size = Number(this.dataset.size ?? 0);
    return { width: size, height: size, x: 0, y: 0, top: 0, left: 0, right: size, bottom: size, toJSON: () => ({}) };
  });
});
afterEach(() => {
  for (const { root, host } of mounted.splice(0)) {
    act(() => root.unmount());
    host.remove();
  }
  vi.restoreAllMocks();
});

const pane = (key: string, size: number, weight = 1): ReactNode =>
  createElement("div", { key, "data-testid": key, "data-size": size, style: { "--col-weight": weight } as Record<string, number> });

function mount(aKey: string, aSize: number, dispatch = vi.fn()) {
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  mounted.push({ root, host });
  const render = (key: string, size: number) =>
    act(() =>
      root.render(
        createElement(
          "div",
          { "data-part": "slot-grid" },
          pane(key, size),
          createElement(SlotResizeHandle, { kind: "column", index: 1, weights: [1, 1], dispatch }),
          pane("b", 500),
        ),
      ),
    );
  render(aKey, aSize);
  const handle = () => host.querySelector<HTMLElement>('[role="separator"]');
  return { host, render, handle, dispatch };
}

const tick = () => act(() => new Promise<void>((resolve) => setTimeout(resolve, 0)));

function pointer(el: HTMLElement, type: string, init: PointerEventInit = {}) {
  act(() => {
    el.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, pointerId: 1, isPrimary: true, button: 0, buttons: 1, ...init }));
  });
}

describe("SlotResizeHandle (FUG-320)", () => {
  it("reports the leading pane's size and the 280px minimum of each neighbour", () => {
    const { handle } = mount("a1", 500);
    expect(handle()?.getAttribute("aria-valuenow")).toBe("500");
    expect(handle()?.getAttribute("aria-valuemin")).toBe("280");
    expect(handle()?.getAttribute("aria-valuemax")).toBe("720");
  });

  it("follows a neighbour that remounts under a handle that stays", async () => {
    const { render, handle, host, dispatch } = mount("a1", 500);
    // The slot's kind changed: its host remounts with a new key, the handle does not.
    render("a2", 400);
    await tick();
    expect(handle()?.getAttribute("aria-valuenow")).toBe("400");
    expect(handle()?.getAttribute("aria-valuemax")).toBe("620");
    // The keyboard and the drag act on the new pane too.
    const handleEl = handle();
    if (!handleEl) throw new Error("no handle");
    act(() => {
      handleEl.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true, cancelable: true }));
    });
    expect(dispatch).toHaveBeenCalledTimes(1);
    const a2 = host.querySelector<HTMLElement>('[data-testid="a2"]');
    expect(a2?.style.getPropertyValue("--col-weight")).not.toBe("1");
  });

  it("paints weights while dragging, dispatches once on release and nothing for a click", () => {
    const { handle, host, dispatch } = mount("a1", 500);
    const el = handle();
    if (!el) throw new Error("no handle");
    pointer(el, "pointerdown", { clientX: 0 });
    pointer(el, "pointermove", { clientX: 100 });
    expect(host.querySelector<HTMLElement>('[data-part="slot-grid"]')?.getAttribute("data-resizing")).toBe("column");
    expect(Number(host.querySelector<HTMLElement>('[data-testid="a1"]')?.style.getPropertyValue("--col-weight"))).toBeCloseTo(1.2, 3);
    expect(dispatch).not.toHaveBeenCalled();
    pointer(el, "pointerup", { clientX: 100, buttons: 0 });
    expect(dispatch).toHaveBeenCalledTimes(1);
    expect(dispatch.mock.calls[0]?.[0]).toMatchObject({ type: "resize_columns", index: 0 });

    dispatch.mockClear();
    pointer(el, "pointerdown", { clientX: 0 });
    pointer(el, "pointerup", { clientX: 0, buttons: 0 });
    expect(dispatch).not.toHaveBeenCalled();
  });

  it("leaves no resize flag and no painted weight behind when it unmounts mid-drag", () => {
    const { handle, host, dispatch } = mount("a1", 500);
    const el = handle();
    if (!el) throw new Error("no handle");
    pointer(el, "pointerdown", { clientX: 0 });
    pointer(el, "pointermove", { clientX: 100 });
    const grid = host.querySelector<HTMLElement>('[data-part="slot-grid"]');
    const a = host.querySelector<HTMLElement>('[data-testid="a1"]');
    const entry = mounted[0];
    if (!entry) throw new Error("not mounted");
    act(() => entry.root.render(createElement("div", { "data-part": "slot-grid" }, pane("a1", 500), pane("b", 500))));
    expect(host.querySelector('[data-part="slot-grid"]')?.hasAttribute("data-resizing")).toBe(false);
    expect(grid?.hasAttribute("data-resizing")).toBe(false);
    expect(a?.style.getPropertyValue("--col-weight")).toBe("1");
    expect(dispatch).not.toHaveBeenCalled();
  });
});
