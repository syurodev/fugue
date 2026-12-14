// @vitest-environment happy-dom
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ResizeHandle, type ResizeHandleProps } from "./ResizeHandle";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const mounted: Array<{ root: Root; host: HTMLElement }> = [];
afterEach(() => {
  for (const { root, host } of mounted.splice(0)) {
    act(() => root.unmount());
    host.remove();
  }
});

function mount(extra: Partial<ResizeHandleProps> = {}) {
  const calls = { onResize: vi.fn(), onResizeStart: vi.fn(), onResizeEnd: vi.fn(), onReset: vi.fn() };
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  act(() =>
    root.render(
      createElement(ResizeHandle, {
        axis: "horizontal",
        label: "Resize sidebar",
        value: 300,
        min: 200,
        max: 480,
        ...calls,
        ...extra,
      }),
    ),
  );
  mounted.push({ root, host });
  const handle = host.querySelector<HTMLElement>('[role="separator"]');
  if (!handle) throw new Error("no separator");
  return { handle, ...calls };
}

function press(el: HTMLElement, key: string, init: KeyboardEventInit = {}) {
  const event = new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true, ...init });
  act(() => {
    el.dispatchEvent(event);
  });
  return event;
}

describe("ResizeHandle keyboard behaviour (FUG-320)", () => {
  it("is a focusable separator that reports its value and range", () => {
    const { handle } = mount();
    expect(handle.getAttribute("role")).toBe("separator");
    expect(handle.getAttribute("aria-orientation")).toBe("vertical");
    expect(handle.getAttribute("aria-label")).toBe("Resize sidebar");
    expect(handle.getAttribute("aria-valuenow")).toBe("300");
    expect(handle.getAttribute("aria-valuemin")).toBe("200");
    expect(handle.getAttribute("aria-valuemax")).toBe("480");
    expect(handle.tabIndex).toBe(0);
  });

  it("is a horizontal separator for a handle between stacked panes", () => {
    const { handle } = mount({ axis: "vertical" });
    expect(handle.getAttribute("aria-orientation")).toBe("horizontal");
  });

  it("moves by 16px with the arrow keys and by 64px with Shift, as one start-resize-end each", () => {
    const { handle, onResize, onResizeStart, onResizeEnd } = mount();
    const event = press(handle, "ArrowRight");
    expect(event.defaultPrevented).toBe(true);
    expect(onResize).toHaveBeenLastCalledWith(316);
    press(handle, "ArrowLeft");
    expect(onResize).toHaveBeenLastCalledWith(284);
    press(handle, "ArrowRight", { shiftKey: true });
    expect(onResize).toHaveBeenLastCalledWith(364);
    press(handle, "ArrowUp", { shiftKey: true });
    expect(onResize).toHaveBeenLastCalledWith(236);
    expect(onResizeStart).toHaveBeenCalledTimes(4);
    expect(onResizeEnd).toHaveBeenCalledTimes(4);
    expect(onResizeEnd).toHaveBeenLastCalledWith(true);
  });

  it("goes to min on Home and to max on End", () => {
    const { handle, onResize } = mount();
    press(handle, "Home");
    expect(onResize).toHaveBeenLastCalledWith(200);
    press(handle, "End");
    expect(onResize).toHaveBeenLastCalledWith(480);
  });

  it("does nothing at an end of the range, for other keys and with a modifier", () => {
    const { handle, onResize } = mount({ value: 200 });
    press(handle, "ArrowLeft");
    press(handle, "a");
    press(handle, "ArrowRight", { ctrlKey: true });
    expect(onResize).not.toHaveBeenCalled();
  });

  it("ignores keys of an input method composition", () => {
    const { handle, onResize } = mount();
    press(handle, "ArrowRight", { isComposing: true });
    expect(onResize).not.toHaveBeenCalled();
  });

  it("resets on double-click", () => {
    const { handle, onReset } = mount();
    act(() => {
      handle.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    });
    expect(onReset).toHaveBeenCalledTimes(1);
  });
});
