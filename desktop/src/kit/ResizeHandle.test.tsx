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
    expect(onResizeEnd).toHaveBeenLastCalledWith(true, 236);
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

function pointer(el: HTMLElement, type: string, init: PointerEventInit = {}) {
  act(() => {
    el.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, pointerId: 1, isPrimary: true, button: 0, buttons: 1, ...init }));
  });
}

describe("ResizeHandle pointer drag (FUG-320)", () => {
  it("follows the pointer from the value at the press, clamped, and commits the final size on release", () => {
    const { handle, onResize, onResizeStart, onResizeEnd } = mount();
    pointer(handle, "pointerdown", { clientX: 100 });
    expect(onResizeStart).toHaveBeenCalledTimes(1);
    expect(handle.getAttribute("data-resizing")).toBe("true");
    pointer(handle, "pointermove", { clientX: 150 });
    expect(onResize).toHaveBeenLastCalledWith(350);
    pointer(handle, "pointermove", { clientX: 900 });
    expect(onResize).toHaveBeenLastCalledWith(480);
    pointer(handle, "pointerup", { buttons: 0 });
    expect(onResizeEnd).toHaveBeenCalledWith(true, 480);
    expect(handle.hasAttribute("data-resizing")).toBe(false);
  });

  it("uses the vertical coordinate for a handle between stacked panes", () => {
    const { handle, onResize } = mount({ axis: "vertical" });
    pointer(handle, "pointerdown", { clientX: 5, clientY: 100 });
    pointer(handle, "pointermove", { clientX: 900, clientY: 120 });
    expect(onResize).toHaveBeenLastCalledWith(320);
  });

  it("puts the start size back on Escape and ignores the pointer afterwards", () => {
    const { handle, onResize, onResizeEnd } = mount();
    pointer(handle, "pointerdown", { clientX: 100 });
    pointer(handle, "pointermove", { clientX: 160 });
    press(handle, "Escape");
    expect(onResize).toHaveBeenLastCalledWith(300);
    expect(onResizeEnd).toHaveBeenCalledWith(false, 300);
    pointer(handle, "pointermove", { clientX: 200 });
    pointer(handle, "pointerup", { buttons: 0 });
    expect(onResizeEnd).toHaveBeenCalledTimes(1);
  });

  it("restores the start size on pointercancel and on a lost capture that no pointerup preceded", () => {
    for (const type of ["pointercancel", "lostpointercapture"]) {
      const { handle, onResize, onResizeEnd } = mount();
      pointer(handle, "pointerdown", { clientX: 100 });
      pointer(handle, "pointermove", { clientX: 160 });
      pointer(handle, type);
      expect(onResize).toHaveBeenLastCalledWith(300);
      expect(onResizeEnd).toHaveBeenCalledWith(false, 300);
    }
  });

  it("does not report a lost capture after a release as a second end", () => {
    const { handle, onResizeEnd } = mount();
    pointer(handle, "pointerdown", { clientX: 100 });
    pointer(handle, "pointermove", { clientX: 160 });
    pointer(handle, "pointerup", { buttons: 0 });
    pointer(handle, "lostpointercapture");
    expect(onResizeEnd).toHaveBeenCalledTimes(1);
    expect(onResizeEnd).toHaveBeenCalledWith(true, 360);
  });

  it("ends a drag whose button was released out of sight, and one whose window lost focus, without committing", () => {
    const moved = mount();
    pointer(moved.handle, "pointerdown", { clientX: 100 });
    pointer(moved.handle, "pointermove", { clientX: 160 });
    pointer(moved.handle, "pointermove", { clientX: 170, buttons: 0 });
    expect(moved.onResizeEnd).toHaveBeenCalledWith(false, 300);

    const blurred = mount();
    pointer(blurred.handle, "pointerdown", { clientX: 100 });
    pointer(blurred.handle, "pointermove", { clientX: 160 });
    act(() => {
      window.dispatchEvent(new Event("blur"));
    });
    expect(blurred.onResizeEnd).toHaveBeenCalledWith(false, 300);
  });

  it("commits nothing for a press that did not move", () => {
    const { handle, onResizeEnd } = mount();
    pointer(handle, "pointerdown", { clientX: 100 });
    pointer(handle, "pointerup", { clientX: 100, buttons: 0 });
    expect(onResizeEnd).toHaveBeenCalledTimes(1);
    expect(onResizeEnd).toHaveBeenCalledWith(false, 300);
  });

  it("ends the drag, uncommitted, when it unmounts mid-drag", () => {
    const { handle, onResizeEnd } = mount();
    pointer(handle, "pointerdown", { clientX: 100 });
    pointer(handle, "pointermove", { clientX: 160 });
    for (const { root, host } of mounted.splice(0)) {
      act(() => root.unmount());
      host.remove();
    }
    expect(onResizeEnd).toHaveBeenCalledWith(false, 300);
  });
});
