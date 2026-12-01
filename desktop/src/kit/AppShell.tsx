import type { ReactNode } from "react";
import { cn } from "./cn";

export interface AppShellProps {
  titleBar?: ReactNode;
  rail?: ReactNode;
  sidebar?: ReactNode;
  banner?: ReactNode;
  children?: ReactNode;
  className?: string;
}

/**
 * Outer Islands application shell on `bg-app-bg` with 4px (`gap-1 px-1 pb-1`) island gutters.
 */
export function AppShell({ titleBar, rail, sidebar, banner, children, className }: AppShellProps) {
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
          <div data-part="app-shell-rail" className="flex w-12 shrink-0 flex-col">
            {rail}
          </div>
        ) : null}

        <div data-part="app-shell-content" className="flex min-h-0 min-w-0 flex-1 gap-1">
          {sidebar ? (
            <div data-part="app-shell-sidebar" className="flex min-h-0 shrink-0">
              {sidebar}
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
