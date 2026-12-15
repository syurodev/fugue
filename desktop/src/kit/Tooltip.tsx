import { Tooltip as BaseTooltip } from "@base-ui/react/tooltip";
import type { ReactElement, ReactNode } from "react";
import { cn } from "./cn";
import { Kbd } from "./Kbd";

export interface TooltipProviderProps {
  delay?: number;
  closeDelay?: number;
  children: ReactNode;
}

/**
 * Coordinates hover delay and fast hopping across adjacent tooltips (§6.7).
 */
export function TooltipProvider({ delay = 500, closeDelay = 0, children }: TooltipProviderProps) {
  return (
    <BaseTooltip.Provider delay={delay} closeDelay={closeDelay}>
      {children}
    </BaseTooltip.Provider>
  );
}

export interface TooltipProps {
  content: ReactNode;
  shortcut?: string;
  side?: "top" | "bottom" | "left" | "right";
  align?: "start" | "center" | "end";
  sideOffset?: number;
  children: ReactElement;
  className?: string;
  /** Keeps the tooltip closed (for example while the trigger is being dragged). Default: enabled. */
  disabled?: boolean;
}

/**
 * Floating tooltip (§6.7) backed by Base UI Tooltip on SurfaceRaised + BorderSubtle + ElevationFloat.
 */
export function Tooltip({ content, shortcut, side = "top", align = "center", sideOffset = 6, children, className, disabled }: TooltipProps) {
  return (
    <BaseTooltip.Root disabled={disabled}>
      <BaseTooltip.Trigger render={children} />
      <BaseTooltip.Portal>
        <BaseTooltip.Positioner side={side} align={align} sideOffset={sideOffset} className="z-tooltip pointer-events-none outline-none">
          <BaseTooltip.Popup
            className={cn(
              "inline-flex items-center gap-md rounded-md border border-border-subtle bg-surface-raised px-md py-xs text-small text-fg shadow-float",
              "origin-[var(--transform-origin)] transition-[opacity,transform] duration-[var(--duration-snappy)]",
              "data-[starting-style]:scale-95 data-[starting-style]:opacity-0 data-[ending-style]:scale-95 data-[ending-style]:opacity-0",
              className,
            )}
          >
            <span>{content}</span>
            {shortcut ? <Kbd>{shortcut}</Kbd> : null}
          </BaseTooltip.Popup>
        </BaseTooltip.Positioner>
      </BaseTooltip.Portal>
    </BaseTooltip.Root>
  );
}
