import { type ReactNode, type TransitionEvent, useEffect, useRef, useState } from "react";
import { cn } from "./cn";
import { SMOOTH_TRANSITION_FALLBACK_MS } from "./tokens";

export interface AppShellProps {
  titleBar?: ReactNode;
  rail?: ReactNode;
  sidebar?: ReactNode;
  /** Collapses the sidebar island with a smooth width and opacity transition when true. */
  sidebarCollapsed?: boolean;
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
export function AppShell({ titleBar, rail, sidebar, sidebarCollapsed = false, banner, children, className }: AppShellProps) {
  const hasSidebar = Boolean(sidebar);
  const [rendered, setRendered] = useState(hasSidebar && !sidebarCollapsed);
  const [expanded, setExpanded] = useState(hasSidebar && !sidebarCollapsed);
  const sidebarRef = useRef<HTMLDivElement | null>(null);
  const collapsedRef = useRef(sidebarCollapsed);
  collapsedRef.current = sidebarCollapsed;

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
      // Flush the initial collapsed width before expanding so CSS transitions from 0px to 260px.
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

        <div data-part="app-shell-content" className="flex min-h-0 min-w-0 flex-1 gap-1">
          {hasSidebar && rendered ? (
            <div
              ref={sidebarRef}
              data-part="app-shell-sidebar"
              data-collapsed={expanded ? "false" : "true"}
              inert={!expanded || undefined}
              onTransitionEnd={handleSidebarTransitionEnd}
              className={cn(
                "kit-sidebar-panel flex min-h-0 shrink-0 overflow-hidden rounded-xl",
                expanded ? "mr-0 w-[260px] opacity-100" : "-mr-1 w-0 opacity-0",
              )}
            >
              <div className="flex h-full w-[260px] shrink-0">{sidebar}</div>
            </div>
          ) : null}

          <main data-part="app-shell-main" className="flex min-h-0 min-w-0 flex-1 gap-1">
            {children}
          </main>
        </div>
      </div>
    </div>
  );
}
