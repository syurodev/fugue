// @vitest-environment happy-dom
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AppShell } from "./AppShell";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const mounted: Array<{ root: Root; host: HTMLElement }> = [];
afterEach(() => {
  for (const { root, host } of mounted.splice(0)) {
    act(() => root.unmount());
    host.remove();
  }
});

function setup(width = 260) {
  const onSidebarWidthChange = vi.fn();
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  mounted.push({ root, host });
  // A new `sidebar` element each time, as a parent re-render makes one.
  const render = (w = width, sidebarCollapsed = false) =>
    act(() =>
      root.render(
        createElement(
          AppShell,
          { sidebar: createElement("aside", null, "Side"), sidebarWidth: w, sidebarCollapsed, onSidebarWidthChange },
          createElement("div", null, "Grid"),
        ),
      ),
    );
  render();
  const handle = host.querySelector<HTMLElement>('[data-testid="sidebar-resize-handle"]');
  const content = host.querySelector<HTMLElement>('[data-part="app-shell-content"]');
  if (!handle || !content) throw new Error("shell not rendered");
  return { handle, content, render, onSidebarWidthChange };
}

function pointer(el: HTMLElement, type: string, init: PointerEventInit = {}) {
  act(() => {
    el.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, pointerId: 1, isPrimary: true, button: 0, buttons: 1, ...init }));
  });
}

describe("AppShell sidebar resize (FUG-320)", () => {
  it("starts at the given width and exposes it on the handle", () => {
    const { handle, content } = setup(300);
    expect(content.style.getPropertyValue("--sidebar-w")).toBe("300px");
    expect(handle.getAttribute("aria-valuenow")).toBe("300");
  });

  it("commits the dragged width even when the shell re-renders in the middle of the drag", () => {
    const { handle, content, render, onSidebarWidthChange } = setup(260);
    pointer(handle, "pointerdown", { clientX: 0 });
    pointer(handle, "pointermove", { clientX: 140 });
    expect(content.style.getPropertyValue("--sidebar-w")).toBe("400px");
    // Any parent render, with the saved width unchanged.
    render(260);
    expect(content.style.getPropertyValue("--sidebar-w")).toBe("400px");
    pointer(handle, "pointerup", { clientX: 140, buttons: 0 });
    expect(onSidebarWidthChange).toHaveBeenCalledTimes(1);
    expect(onSidebarWidthChange).toHaveBeenCalledWith(400);
  });

  it("puts the saved width back when the drag is cancelled, and commits nothing", () => {
    const { handle, content, onSidebarWidthChange } = setup(260);
    pointer(handle, "pointerdown", { clientX: 0 });
    pointer(handle, "pointermove", { clientX: 100 });
    pointer(handle, "pointercancel");
    expect(content.style.getPropertyValue("--sidebar-w")).toBe("260px");
    expect(onSidebarWidthChange).not.toHaveBeenCalled();
  });

  it("does not report a click that did not move", () => {
    const { handle, onSidebarWidthChange } = setup(260);
    pointer(handle, "pointerdown", { clientX: 0 });
    pointer(handle, "pointerup", { clientX: 0, buttons: 0 });
    expect(onSidebarWidthChange).not.toHaveBeenCalled();
  });

  it("resets to 260 on double-click, clamps at the limits, and keeps the resize flag while a newer resize runs", () => {
    const { handle, content, onSidebarWidthChange } = setup(400);
    act(() => {
      handle.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    });
    expect(onSidebarWidthChange).toHaveBeenLastCalledWith(260);
    expect(content.style.getPropertyValue("--sidebar-w")).toBe("260px");
    pointer(handle, "pointerdown", { clientX: 0 });
    pointer(handle, "pointermove", { clientX: -9000 });
    expect(content.style.getPropertyValue("--sidebar-w")).toBe("200px");
  });

  it("ends a drag, uncommitted, when the sidebar collapses in the middle of it", () => {
    const { handle, content, render, onSidebarWidthChange } = setup(260);
    pointer(handle, "pointerdown", { clientX: 0 });
    pointer(handle, "pointermove", { clientX: 100 });
    expect(content.style.getPropertyValue("--sidebar-w")).toBe("360px");
    render(260, true);
    expect(content.style.getPropertyValue("--sidebar-w")).toBe("260px");
    expect(onSidebarWidthChange).not.toHaveBeenCalled();
  });
});
