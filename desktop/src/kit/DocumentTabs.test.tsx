// @vitest-environment happy-dom
import { act, createElement } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { type DocumentTab, DocumentTabs } from "./DocumentTabs";
import { TooltipProvider } from "./Tooltip";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const mounted: Array<{ root: Root; host: HTMLElement }> = [];
afterEach(() => {
  for (const { root, host } of mounted.splice(0)) {
    act(() => root.unmount());
    host.remove();
  }
});

const icon = (id: string) => createElement("svg", { "data-testid": `icon-${id}`, "aria-hidden": "true" });
const tab = (id: string, extra: Partial<DocumentTab> = {}): DocumentTab => ({ id, label: `${id}.ts`, icon: icon(id), ...extra });

function mount(tabs: DocumentTab[], value: string, handlers: { onValueChange?: (id: string) => void; onClose?: (id: string) => void } = {}) {
  const host = document.createElement("div");
  document.body.append(host);
  const root = createRoot(host);
  act(() =>
    root.render(
      createElement(
        TooltipProvider,
        null,
        createElement(DocumentTabs, {
          tabs,
          value,
          onValueChange: handlers.onValueChange ?? (() => {}),
          onClose: handlers.onClose ?? (() => {}),
          "aria-label": "Open docs",
          stripPart: "strip",
          tabPart: "doc-tab",
        }),
      ),
    ),
  );
  mounted.push({ root, host });
  return host;
}

describe("DocumentTabs", () => {
  it("renders the default variant with one tab per document", () => {
    const host = mount([tab("a"), tab("b")], "a");
    const list = host.querySelector('[role="tablist"]');
    expect(list?.getAttribute("data-variant")).toBe("default");
    expect(list?.getAttribute("aria-label")).toBe("Open docs");
    expect(host.querySelector('[data-part="strip"]')).toBe(list);
    expect(host.querySelectorAll('[data-part="doc-tab"]')).toHaveLength(2);
    expect(host.querySelector('[data-part="doc-tab"][data-selected] [role="tab"]')?.textContent).toBe("a.ts");
  });

  it("shows each tab's icon before its label, hidden from the accessibility tree", () => {
    const host = mount([tab("a"), tab("b")], "a");
    const trigger = host.querySelectorAll('[role="tab"]')[1] as HTMLElement;
    const svg = trigger.querySelector('[data-testid="icon-b"]');
    expect(svg?.getAttribute("aria-hidden")).toBe("true");
    expect(trigger.firstElementChild).toBe(svg);
    expect(trigger.textContent).toBe("b.ts");
  });

  it("closes a tab from its labelled button without selecting it", () => {
    const onClose = vi.fn();
    const onValueChange = vi.fn();
    const host = mount([tab("a"), tab("b")], "a", { onClose, onValueChange });
    const button = host.querySelector<HTMLButtonElement>('button[aria-label="Close b.ts"]');
    expect(button).not.toBeNull();
    act(() => button?.click());
    expect(onClose).toHaveBeenCalledWith("b");
    expect(onValueChange).not.toHaveBeenCalled();
  });

  it("shows a trailing badge and the modified flag", () => {
    const host = mount([tab("a", { badge: createElement("span", { "data-testid": "badge" }, "key"), modified: true }), tab("b")], "a");
    const first = host.querySelector('[data-part="doc-tab"]');
    expect(first?.getAttribute("data-modified")).toBe("true");
    expect(first?.querySelector('[role="tab"] [data-testid="badge"]')?.textContent).toBe("key");
    expect(host.querySelectorAll("[data-modified]")).toHaveLength(1);
  });

  it("selects a tab on click and keeps one roving tab stop for the keyboard", () => {
    const onValueChange = vi.fn();
    const host = mount([tab("a"), tab("b"), tab("c")], "a", { onValueChange });
    const triggers = host.querySelectorAll<HTMLElement>('[role="tab"]');
    act(() => triggers[2]?.click());
    expect(onValueChange).toHaveBeenLastCalledWith("c");
    // Arrow, Home and End movement is Base UI's own (the e2e tab-strip spec drives it in a real layout); here the roving tab stop it needs.
    expect(Array.from(triggers).map((t) => t.getAttribute("tabindex"))).toEqual(["0", "-1", "-1"]);
  });

  it("scrolls the active tab into view", () => {
    const host = document.createElement("div");
    document.body.append(host);
    const root = createRoot(host);
    mounted.push({ root, host });
    const tabs = [tab("a"), tab("b"), tab("c")];
    const render = (value: string) =>
      act(() =>
        root.render(
          createElement(TooltipProvider, null, createElement(DocumentTabs, { tabs, value, onValueChange: () => {}, onClose: () => {}, "aria-label": "x" })),
        ),
      );
    render("a");
    const strip = host.querySelector<HTMLElement>('[role="tablist"]');
    if (!strip) throw new Error("no strip");
    // happy-dom has no layout: give the strip a 100px window and put the active tab past its right edge.
    strip.getBoundingClientRect = () => ({ left: 0, right: 100, top: 0, bottom: 10, width: 100, height: 10, x: 0, y: 0, toJSON: () => ({}) });
    for (const el of host.querySelectorAll<HTMLElement>('[data-part="document-tab"]')) {
      const index = Array.from(host.querySelectorAll('[data-part="document-tab"]')).indexOf(el);
      el.getBoundingClientRect = () => ({
        left: 80 + index * 60,
        right: 140 + index * 60,
        top: 0,
        bottom: 10,
        width: 60,
        height: 10,
        x: 0,
        y: 0,
        toJSON: () => ({}),
      });
    }
    strip.scrollLeft = 0;
    render("c");
    expect(strip.scrollLeft).toBe(140 + 2 * 60 - 100);
  });

  it("ties each tab to its panel both ways when it renders the panels", () => {
    const host = document.createElement("div");
    document.body.append(host);
    const root = createRoot(host);
    mounted.push({ root, host });
    act(() =>
      root.render(
        createElement(
          TooltipProvider,
          null,
          createElement(DocumentTabs, {
            tabs: [tab("a"), tab("b")],
            value: "a",
            onValueChange: () => {},
            onClose: () => {},
            "aria-label": "x",
            renderPanel: (t: DocumentTab) => createElement("p", null, `panel ${t.id}`),
          }),
        ),
      ),
    );
    const triggers = host.querySelectorAll<HTMLElement>('[role="tab"]');
    const panels = host.querySelectorAll<HTMLElement>('[role="tabpanel"]');
    expect(panels).toHaveLength(2);
    triggers.forEach((trigger, i) => {
      const controls = trigger.getAttribute("aria-controls");
      expect(controls).toBeTruthy();
      expect(panels[i]?.id).toBe(controls);
      expect(panels[i]?.getAttribute("aria-labelledby")).toBe(trigger.id);
    });
    expect(panels[0]?.textContent).toBe("panel a");
  });

  it("keeps the close buttons out of the tab order and closes the focused tab with Delete or Backspace", () => {
    const onClose = vi.fn();
    const host = mount([tab("a"), tab("b")], "a", { onClose });
    for (const button of host.querySelectorAll<HTMLElement>("button[aria-label^='Close']")) expect(button.getAttribute("tabindex")).toBe("-1");
    const second = host.querySelectorAll<HTMLElement>('[role="tab"]')[1];
    act(() => {
      second?.dispatchEvent(new KeyboardEvent("keydown", { key: "Delete", bubbles: true, cancelable: true }));
    });
    expect(onClose).toHaveBeenLastCalledWith("b");
    act(() => {
      second?.dispatchEvent(new KeyboardEvent("keydown", { key: "Backspace", bubbles: true, cancelable: true }));
    });
    expect(onClose).toHaveBeenCalledTimes(2);
    // A key on the close button is not a tab key: nothing extra closes.
    const button = host.querySelector<HTMLElement>("button[aria-label='Close a.ts']");
    act(() => {
      button?.dispatchEvent(new KeyboardEvent("keydown", { key: "Delete", bubbles: true, cancelable: true }));
    });
    expect(onClose).toHaveBeenCalledTimes(2);
  });
});
