import { CSPProvider } from "@base-ui/react/csp-provider";
import { ScrollArea as BaseScrollArea } from "@base-ui/react/scroll-area";
import type { ReactNode } from "react";
import { cn } from "./cn";

export interface ScrollAreaProps {
  children: ReactNode;
  orientation?: "vertical" | "horizontal" | "both";
  className?: string;
  viewportClassName?: string;
}

/**
 * Scrollable container (§6.29) backed by Base UI ScrollArea with thin fading scrollbars.
 */
export function ScrollArea({ children, orientation = "vertical", className, viewportClassName }: ScrollAreaProps) {
  const showVertical = orientation === "vertical" || orientation === "both";
  const showHorizontal = orientation === "horizontal" || orientation === "both";

  return (
    <CSPProvider disableStyleElements>
      <BaseScrollArea.Root className={cn("relative overflow-hidden", className)}>
        <BaseScrollArea.Viewport className={cn("kit-focus-ring size-full overscroll-contain", viewportClassName)}>
          <BaseScrollArea.Content
            className={showHorizontal ? "min-w-full" : "!block w-full min-w-0 max-w-full"}
            style={showHorizontal ? undefined : { minWidth: 0 }}
          >
            {children}
          </BaseScrollArea.Content>
        </BaseScrollArea.Viewport>

        {showVertical ? (
          <BaseScrollArea.Scrollbar
            orientation="vertical"
            className={cn(
              "flex w-[var(--space-md)] touch-none select-none p-[var(--space-xxs)] transition-opacity duration-[var(--duration-snappy)]",
              "opacity-0 data-[hovering]:opacity-100 data-[scrolling]:opacity-100",
            )}
          >
            <BaseScrollArea.Thumb className="w-full flex-1 rounded-full bg-line-rest hover:bg-fg-subtle" />
          </BaseScrollArea.Scrollbar>
        ) : null}

        {showHorizontal ? (
          <BaseScrollArea.Scrollbar
            orientation="horizontal"
            className={cn(
              "flex h-[var(--space-md)] touch-none select-none p-[var(--space-xxs)] transition-opacity duration-[var(--duration-snappy)]",
              "opacity-0 data-[hovering]:opacity-100 data-[scrolling]:opacity-100",
            )}
          >
            <BaseScrollArea.Thumb className="h-full flex-1 rounded-full bg-line-rest hover:bg-fg-subtle" />
          </BaseScrollArea.Scrollbar>
        ) : null}

        {showVertical && showHorizontal ? <BaseScrollArea.Corner /> : null}
      </BaseScrollArea.Root>
    </CSPProvider>
  );
}
