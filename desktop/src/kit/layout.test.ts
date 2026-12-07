import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { AppShell } from "./AppShell";
import { SidebarItem, SidebarSection, SidebarShell } from "./SidebarShell";
import { EmptyState, PanelCard, type SlotChrome, SlotContainer, slotBodyClass, slotFooterClass } from "./SlotContainer";
import { BOTTOM_FOLLOW_THRESHOLD_PX, isAtScrollBottom, nextFollowBottomState, shouldShowLatestButton } from "./VirtualList";

describe("VirtualList followBottom state machine", () => {
  it("reports bottom when content fits within viewport or is within threshold", () => {
    expect(isAtScrollBottom(0, 500, 400)).toBe(true);
    expect(isAtScrollBottom(580, 400, 1000)).toBe(true); // 1000 - 980 = 20 <= 24
    expect(isAtScrollBottom(575, 400, 1000)).toBe(false); // 1000 - 975 = 25 > 24
    expect(BOTTOM_FOLLOW_THRESHOLD_PX).toBe(24);
  });

  it("disengages immediately on upward scroll and re-engages upon reaching bottom", () => {
    // Initially pinned at bottom (scrollTop=600, client=400, scrollHeight=1000)
    expect(nextFollowBottomState(true, 600, 600, 400, 1000)).toBe(true);

    // User scrolls upward by 12px (still within 24px threshold, but moved up off exact bottom) -> disengages immediately!
    expect(nextFollowBottomState(true, 588, 600, 400, 1000)).toBe(false);

    // User continues scrolling upward
    expect(nextFollowBottomState(false, 400, 588, 400, 1000)).toBe(false);

    // User scrolls back down, not yet at threshold
    expect(nextFollowBottomState(false, 520, 400, 400, 1000)).toBe(false);

    // User scrolls into bottom threshold -> re-engages
    expect(nextFollowBottomState(false, 580, 520, 400, 1000)).toBe(true);
  });

  it("shows floating Latest button only when followBottom is active, unpinned, and items exist", () => {
    expect(shouldShowLatestButton(false, false, 10)).toBe(false);
    expect(shouldShowLatestButton(true, true, 10)).toBe(false);
    expect(shouldShowLatestButton(true, false, 0)).toBe(false);
    expect(shouldShowLatestButton(true, false, 10)).toBe(true);
  });
});

const chromeFor = (title: string): SlotChrome => ({
  ariaLabel: `${title} slot`,
  testId: "slot-test",
  active: true,
  onActivate: () => undefined,
  icon: null,
  title,
  actions: createElement("span", null, "Close"),
});

describe("SlotContainer layout and scroll modes", () => {
  it("aligns centered body and footer to the same max-w-[760px] measure with unified px-4", () => {
    expect(slotBodyClass("centered")).toContain("max-w-[760px]");
    expect(slotBodyClass("centered")).toContain("px-4");
    expect(slotFooterClass("centered")).toContain("max-w-[760px]");
    expect(slotFooterClass("centered")).toContain("px-4");

    expect(slotBodyClass("full")).toBe("w-full p-4");
    expect(slotBodyClass("flush")).toBe("h-full w-full p-0");
  });

  it("renders auto scroll mode with ScrollArea and virtual scroll mode without outer ScrollArea", () => {
    const autoHtml = renderToStaticMarkup(
      createElement(
        SlotContainer,
        {
          layout: "centered",
          scroll: "auto",
          chrome: chromeFor("Header"),
          footer: createElement("span", null, "Footer"),
        },
        createElement(PanelCard, { title: "Card" }, "Body"),
      ),
    );
    expect(autoHtml).toContain('data-part="slot-container"');
    expect(autoHtml).toContain('data-part="slot-header"');
    // The title carries the tooltip trigger's own attributes (FUG-215), so match the tag, not its exact markup.
    expect(autoHtml).toMatch(/<h2 class="truncate text-small font-medium text-fg"[^>]*>Header<\/h2>/);
    expect(autoHtml).toContain('data-slot-active="true"');
    expect(autoHtml).toContain('aria-label="Header slot"');
    expect(autoHtml).toContain('data-part="slot-body"');
    expect(autoHtml).toContain('data-part="slot-footer"');
    expect(autoHtml).toContain('data-part="panel-card"');
    expect(autoHtml).toContain('data-scroll="auto"');
    expect(autoHtml).toContain("base-ui-disable-scrollbar");

    const virtualHtml = renderToStaticMarkup(
      createElement(
        SlotContainer,
        {
          layout: "centered",
          scroll: "virtual",
          chrome: chromeFor("Transcript"),
        },
        createElement("div", { "data-part": "virtual-list" }, "Virtual rows"),
      ),
    );
    expect(virtualHtml).toContain('data-scroll="virtual"');
    expect(virtualHtml).not.toContain("base-ui-disable-scrollbar");
  });

  it("renders the banner as its own shrink-0 flex row above the body with spacing below it (FUG-196)", () => {
    const html = renderToStaticMarkup(
      createElement(
        SlotContainer,
        {
          layout: "centered",
          scroll: "virtual",
          chrome: chromeFor("Session"),
          banner: createElement("div", { "data-testid": "slot-banner-content" }, "Session closed"),
        },
        createElement("div", { "data-part": "virtual-list" }, "Rows"),
      ),
    );
    const bannerAt = html.indexOf('data-part="slot-banner"');
    const bodyAt = html.indexOf('data-part="slot-body"');
    // The banner is a sibling rendered before the body, never inside the scroll container's subtree.
    expect(bannerAt).toBeGreaterThanOrEqual(0);
    expect(bodyAt).toBeGreaterThan(bannerAt);
    expect(html.indexOf("slot-banner-content")).toBeLessThan(bodyAt);
    // `shrink-0` keeps the row's height, and the padding under the banner keeps scrolled content clear of it.
    expect(html).toMatch(/data-part="slot-banner" class="[^"]*\bshrink-0\b[^"]*\bpt-3\b[^"]*\bpb-3\b[^"]*"/);
  });

  it("renders loading, error with Retry, and empty shared states", () => {
    const loadingHtml = renderToStaticMarkup(createElement(SlotContainer, { chrome: chromeFor("S"), loading: true }, "Hidden"));
    expect(loadingHtml).toContain('role="status"');
    expect(loadingHtml).not.toContain("Hidden");

    const errorHtml = renderToStaticMarkup(createElement(SlotContainer, { chrome: chromeFor("S"), error: "Host offline", onRetry: () => undefined }, "Hidden"));
    expect(errorHtml).toContain("Host offline");
    expect(errorHtml).toContain("Retry");

    const emptyHtml = renderToStaticMarkup(
      createElement(SlotContainer, {
        chrome: chromeFor("S"),
        empty: true,
        emptyProps: { title: "No messages", description: "Start a run" },
      }),
    );
    expect(emptyHtml).toContain('data-part="empty-state"');
    expect(emptyHtml).toContain("No messages");

    const standaloneEmpty = renderToStaticMarkup(createElement(EmptyState, { title: "Standalone" }));
    expect(standaloneEmpty).toContain('data-part="empty-state"');
  });

  it("renders AppShell and SidebarShell canonical data-part landmarks and 4px gutters", () => {
    const html = renderToStaticMarkup(
      createElement(
        AppShell,
        {
          titleBar: createElement("div", null, "Title"),
          rail: createElement("nav", null, "Rail"),
          sidebar: createElement(
            SidebarShell,
            { header: createElement("span", null, "Workspaces") },
            createElement(SidebarSection, { label: "Group" }, createElement(SidebarItem, { label: "Item 1", selected: true })),
          ),
        },
        createElement("div", null, "Grid"),
      ),
    );

    expect(html).toContain('data-part="app-shell"');
    expect(html).toContain('data-part="app-shell-titlebar"');
    expect(html).toContain('data-part="app-shell-body"');
    expect(html).toContain("gap-1 overflow-hidden px-1 pb-1");
    expect(html).toContain('data-part="sidebar-shell"');
    expect(html).toContain('data-part="sidebar-section"');
    expect(html).toContain('data-part="sidebar-item"');
    expect(html).toContain('data-collapsed="false"');
    expect(html).toContain("kit-sidebar-panel");

    const collapsedHtml = renderToStaticMarkup(
      createElement(
        AppShell,
        {
          sidebarCollapsed: true,
          sidebar: createElement(SidebarShell, { header: createElement("span", null, "Workspaces") }),
        },
        createElement("div", null, "Grid"),
      ),
    );
    expect(collapsedHtml).not.toContain('data-part="app-shell-sidebar"');
  });
});
