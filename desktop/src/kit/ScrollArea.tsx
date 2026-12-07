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

// Same `--scrollbar-*` tokens as the global native rule in tokens.css (FUG-204): size, inset and colours: a faint thumb at rest, stronger on hover and drag.
const SCROLLBAR_BASE = "flex touch-none select-none p-[var(--scrollbar-inset)] hover:p-[var(--scrollbar-inset-hover)]";
const THUMB_BASE = "flex-1 rounded-full bg-[var(--scrollbar-thumb)] hover:bg-[var(--scrollbar-thumb-hover)] active:bg-[var(--scrollbar-thumb-active)]";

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
          <BaseScrollArea.Scrollbar orientation="vertical" className={cn(SCROLLBAR_BASE, "w-[var(--scrollbar-size)]")}>
            <BaseScrollArea.Thumb className={cn(THUMB_BASE, "w-full")} />
          </BaseScrollArea.Scrollbar>
        ) : null}

        {showHorizontal ? (
          <BaseScrollArea.Scrollbar orientation="horizontal" className={cn(SCROLLBAR_BASE, "h-[var(--scrollbar-size)]")}>
            <BaseScrollArea.Thumb className={cn(THUMB_BASE, "h-full")} />
          </BaseScrollArea.Scrollbar>
        ) : null}

        {showVertical && showHorizontal ? <BaseScrollArea.Corner /> : null}
      </BaseScrollArea.Root>
    </CSPProvider>
  );
}
