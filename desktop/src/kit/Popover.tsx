import { Popover as BasePopover } from "@base-ui/react/popover";
import type { ComponentPropsWithoutRef, ReactElement, ReactNode } from "react";
import { cn } from "./cn";

export interface PopoverProps {
  open?: boolean;
  defaultOpen?: boolean;
  onOpenChange?: (open: boolean) => void;
  trigger: ReactElement;
  title?: string;
  description?: string;
  side?: "top" | "bottom" | "left" | "right";
  align?: "start" | "center" | "end";
  sideOffset?: number;
  children: ReactNode;
  className?: string;
}

/**
 * Anchored floating popover (§6.16) backed by Base UI Popover on SurfaceRaised + BorderSubtle + ElevationFloat.
 */
export function Popover({
  open,
  defaultOpen,
  onOpenChange,
  trigger,
  title,
  description,
  side = "bottom",
  align = "start",
  sideOffset = 6,
  children,
  className,
}: PopoverProps) {
  return (
    <BasePopover.Root open={open} defaultOpen={defaultOpen} onOpenChange={(next) => onOpenChange?.(next)}>
      <BasePopover.Trigger render={trigger} />
      <BasePopover.Portal>
        <BasePopover.Positioner side={side} align={align} sideOffset={sideOffset} className="z-popup outline-none">
          <BasePopover.Popup
            className={cn(
              "max-w-[min(calc(100vw-var(--space-xl)),var(--toast-w))] rounded-lg border border-border-subtle bg-surface-raised p-lg shadow-float outline-none",
              "origin-[var(--transform-origin)] transition-[opacity,transform] duration-[var(--duration-snappy)] ease-[var(--ease-snappy)]",
              "data-[starting-style]:scale-95 data-[starting-style]:opacity-0 data-[ending-style]:scale-95 data-[ending-style]:opacity-0",
              className,
            )}
          >
            {title ? <BasePopover.Title className="text-label text-fg">{title}</BasePopover.Title> : null}
            {description ? <BasePopover.Description className="mt-xxs mb-md text-small text-fg-muted">{description}</BasePopover.Description> : null}
            {children}
          </BasePopover.Popup>
        </BasePopover.Positioner>
      </BasePopover.Portal>
    </BasePopover.Root>
  );
}

export function PopoverClose(props: ComponentPropsWithoutRef<typeof BasePopover.Close>) {
  return <BasePopover.Close {...props} />;
}
