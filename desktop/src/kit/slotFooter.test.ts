import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { observeBlockSize, SLOT_FOOTER_HEIGHT_VAR, type SlotChrome, SlotContainer } from "./SlotContainer";
import {
  BOTTOM_FOLLOW_THRESHOLD_PX,
  FOOTER_CLEARANCE_PX,
  footerEndPadding,
  isAtScrollBottom,
  nextFollowBottomState,
  shouldShowLatestButton,
} from "./VirtualList";

const chrome: SlotChrome = {
  ariaLabel: "Session",
  testId: "slot",
  active: false,
  onActivate: () => {},
  icon: null,
  title: "Session",
  actions: null,
};

class FakeObserver {
  static instances: FakeObserver[] = [];
  observed: unknown[] = [];
  disconnected = false;
  constructor(readonly callback: ResizeObserverCallback) {
    FakeObserver.instances.push(this);
  }
  observe(el: unknown) {
    this.observed.push(el);
  }
  disconnect() {
    this.disconnected = true;
  }
  resize(blockSize: number) {
    const entry = { borderBoxSize: [{ blockSize, inlineSize: 0 }] } as unknown as ResizeObserverEntry;
    this.callback([entry], this as unknown as ResizeObserver);
  }
}

describe("observeBlockSize", () => {
  it("reports the height now, again on every resize, and stops on cleanup", () => {
    FakeObserver.instances = [];
    const el = { offsetHeight: 80 } as HTMLElement;
    const seen: number[] = [];
    const stop = observeBlockSize(el, (h) => seen.push(h), FakeObserver);
    expect(seen).toEqual([80]);
    const [observer] = FakeObserver.instances;
    expect(observer?.observed).toEqual([el]);
    observer?.resize(196);
    observer?.resize(80);
    expect(seen).toEqual([80, 196, 80]);
    stop();
    expect(observer?.disconnected).toBe(true);
  });

  it("falls back to the element height when the entry has no border box", () => {
    FakeObserver.instances = [];
    const el = { offsetHeight: 64 } as HTMLElement;
    const seen: number[] = [];
    observeBlockSize(el, (h) => seen.push(h), FakeObserver);
    FakeObserver.instances[0]?.callback([{} as ResizeObserverEntry], {} as ResizeObserver);
    expect(seen).toEqual([64, 64]);
  });
});

describe("SlotContainer footer placement", () => {
  const render = (footerPlacement?: "flow" | "overlay") =>
    renderToStaticMarkup(
      createElement(SlotContainer, { chrome, footerPlacement, footer: createElement("div", { id: "composer" }) }, createElement("p", null, "body")),
    );

  it("floats an overlay footer inside the body and publishes its height variable there", () => {
    const html = render("overlay");
    const body = html.slice(html.indexOf('data-part="slot-body"'));
    expect(html).toContain('data-footer-placement="overlay"');
    expect(body).toContain(`${SLOT_FOOTER_HEIGHT_VAR}:0px`);
    expect(body).toContain('data-part="slot-footer"');
    expect(body).toContain("absolute");
    expect(body).toContain("z-sticky");
  });

  it("keeps a flow footer after the body, with no height variable", () => {
    for (const html of [render(), render("flow")]) {
      expect(html).toContain('data-footer-placement="flow"');
      expect(html).not.toContain(SLOT_FOOTER_HEIGHT_VAR);
      expect(html.indexOf('data-part="slot-footer"')).toBeGreaterThan(html.indexOf('data-part="slot-body"'));
      expect(html).toContain('<footer data-part="slot-footer" class="shrink-0">');
    }
  });
});

describe("virtual list with a floating footer", () => {
  it("adds one spacing step to the footer height, and nothing without a footer", () => {
    expect(footerEndPadding(0)).toBe(0);
    expect(footerEndPadding(120)).toBe(120 + FOOTER_CLEARANCE_PX);
  });

  it("is pinned only within the threshold of the real end, which includes the bottom padding", () => {
    const clientHeight = 500;
    const scrollHeight = 2000 + footerEndPadding(120);
    const max = scrollHeight - clientHeight;
    expect(isAtScrollBottom(max, clientHeight, scrollHeight)).toBe(true);
    expect(isAtScrollBottom(max - BOTTOM_FOLLOW_THRESHOLD_PX, clientHeight, scrollHeight)).toBe(true);
    // Scrolled to where the last row meets the composer's top edge is already off the end.
    expect(isAtScrollBottom(max - footerEndPadding(120), clientHeight, scrollHeight)).toBe(false);
    expect(nextFollowBottomState(true, max - 200, max, clientHeight, scrollHeight)).toBe(false);
    expect(nextFollowBottomState(false, max, max - 200, clientHeight, scrollHeight)).toBe(true);
  });

  it("shows Latest only while following is on, the end is off screen and there are rows", () => {
    expect(shouldShowLatestButton(true, false, 3)).toBe(true);
    expect(shouldShowLatestButton(true, true, 3)).toBe(false);
    expect(shouldShowLatestButton(true, false, 0)).toBe(false);
  });
});
