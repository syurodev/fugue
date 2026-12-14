import { type CSSProperties, type ReactNode, type TransitionEvent, useEffect, useRef, useState } from "react";
import { cn } from "./cn";
import { ResizeHandle } from "./ResizeHandle";
import { clampSidebarWidth, SIDEBAR_WIDTH_DEFAULT, SIDEBAR_WIDTH_MAX, SIDEBAR_WIDTH_MIN } from "./resizeModel";
import { SMOOTH_TRANSITION_FALLBACK_MS } from "./tokens";

export interface AppShellProps {
  titleBar?: ReactNode;
  rail?: ReactNode;
  sidebar?: ReactNode;
  /** Collapses the sidebar island with a smooth width and opacity transition when true. */
  sidebarCollapsed?: boolean;
  /** The sidebar's width in px (200 to 480, 260 by default). The shell moves it while a drag runs and reports the final width. */
  sidebarWidth?: number;
  /** Called once when a drag, a key press or a double-click settles on a new sidebar width. */
  onSidebarWidthChange?: (width: number) => void;
  banner?: ReactNode;
  children?: ReactNode;
  className?: string;
}

function prefersReducedMotion(): boolean {
  return typeof window !== "undefined" && Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)").matches);
}

/**
 * Outer Islands application shell on `bg-app-bg` with 4px (`gap-1 px-1 pb-1`) island gutters.
 */
export function AppShell({
  titleBar,
  rail,
  sidebar,
  sidebarCollapsed = false,
  sidebarWidth = SIDEBAR_WIDTH_DEFAULT,
  onSidebarWidthChange,
  banner,
  children,
  className,
}: AppShellProps) {
  const hasSidebar = Boolean(sidebar);
  const [rendered, setRendered] = useState(hasSidebar && !sidebarCollapsed);
  const [expanded, setExpanded] = useState(hasSidebar && !sidebarCollapsed);
  const sidebarRef = useRef<HTMLDivElement | null>(null);
  const collapsedRef = useRef(sidebarCollapsed);
  collapsedRef.current = sidebarCollapsed;
  const contentRef = useRef<HTMLDivElement | null>(null);
  const width = clampSidebarWidth(sidebarWidth);
  // Bumped by every resize so a late clean-up from an earlier one cannot end a newer one.
  const resizeToken = useRef(0);

  useEffect(() => {
    if (!hasSidebar) {
      setRendered(false);
      setExpanded(false);
      return;
    }

    if (prefersReducedMotion()) {
      setRendered(!sidebarCollapsed);
      setExpanded(!sidebarCollapsed);
      return;
    }

    if (sidebarCollapsed) {
      setExpanded(false);
      const timer = setTimeout(() => {
        if (collapsedRef.current) setRendered(false);
      }, SMOOTH_TRANSITION_FALLBACK_MS);
      return () => clearTimeout(timer);
    }

    setRendered(true);
    let rafId = 0;
    const rafOuter = requestAnimationFrame(() => {
      // Flush the initial collapsed width before expanding so CSS transitions from 0px to the sidebar width.
      sidebarRef.current?.getBoundingClientRect();
      rafId = requestAnimationFrame(() => {
        if (!collapsedRef.current) setExpanded(true);
      });
    });
    return () => {
      cancelAnimationFrame(rafOuter);
      cancelAnimationFrame(rafId);
    };
  }, [hasSidebar, sidebarCollapsed]);

  const handleSidebarTransitionEnd = (event: TransitionEvent<HTMLDivElement>) => {
    if (event.target !== event.currentTarget || event.propertyName !== "width") return;
    if (collapsedRef.current) setRendered(false);
  };

  // While a drag runs the width goes to the CSS variable directly, so it never re-renders the sidebar.
  const paintWidth = (next: number) => contentRef.current?.style.setProperty("--sidebar-w", `${next}px`);
  const beginResize = () => {
    resizeToken.current += 1;
    sidebarRef.current?.setAttribute("data-resizing", "true");
  };
  const endResize = (committed: boolean, size: number) => {
    const token = resizeToken.current;
    // A cancelled drag, or one that ended where it began, puts the saved width back on screen.
    if (committed) {
      const next = clampSidebarWidth(size);
      paintWidth(next);
      if (next !== width) onSidebarWidthChange?.(next);
    } else paintWidth(width);
    // The collapse transition animates `width`; keep it off until the new width has been laid out, unless another resize began since.
    requestAnimationFrame(() =>
      requestAnimationFrame(() => {
        if (resizeToken.current === token) sidebarRef.current?.removeAttribute("data-resizing");
      }),
    );
  };
  const resetWidth = () => {
    beginResize();
    endResize(true, SIDEBAR_WIDTH_DEFAULT);
  };

  return (
    <div data-part="app-shell" data-testid="app-frame" className={cn("flex h-screen w-screen flex-col overflow-hidden bg-app-bg text-fg", className)}>
      {titleBar ? (
        <div data-part="app-shell-titlebar" className="h-9 w-full shrink-0">
          {titleBar}
        </div>
      ) : null}

      {banner ? (
        <div data-part="app-shell-banner" className="shrink-0 px-1 pb-1">
          {banner}
        </div>
      ) : null}

      <div data-part="app-shell-body" className="flex min-h-0 flex-1 gap-1 overflow-hidden px-1 pb-1">
        {rail ? (
          <div data-part="app-shell-rail" className="flex w-9 shrink-0 flex-col">
            {rail}
          </div>
        ) : null}

        <div
          ref={contentRef}
          data-part="app-shell-content"
          className="relative flex min-h-0 min-w-0 flex-1 gap-1"
          style={{ "--sidebar-w": `${width}px` } as CSSProperties}
        >
          {hasSidebar && rendered ? (
            <div
              ref={sidebarRef}
              data-part="app-shell-sidebar"
              data-collapsed={expanded ? "false" : "true"}
              inert={!expanded || undefined}
              onTransitionEnd={handleSidebarTransitionEnd}
              className={cn(
                "kit-sidebar-panel flex min-h-0 shrink-0 overflow-hidden rounded-xl",
                expanded ? "mr-0 w-[var(--sidebar-w)] opacity-100" : "-mr-1 w-0 opacity-0",
              )}
            >
              <div className="flex h-full w-[var(--sidebar-w)] shrink-0">{sidebar}</div>
            </div>
          ) : null}

          {hasSidebar && rendered && expanded ? (
            <ResizeHandle
              axis="horizontal"
              label="Resize sidebar"
              testId="sidebar-resize-handle"
              value={width}
              min={SIDEBAR_WIDTH_MIN}
              max={SIDEBAR_WIDTH_MAX}
              onResizeStart={beginResize}
              onResize={(next) => paintWidth(Math.round(next))}
              onResizeEnd={endResize}
              onReset={resetWidth}
              className="absolute inset-y-0 left-[var(--sidebar-w)]"
            />
          ) : null}

          <main data-part="app-shell-main" className="flex min-h-0 min-w-0 flex-1 gap-1">
            {children}
          </main>
        </div>
      </div>
    </div>
  );
}
