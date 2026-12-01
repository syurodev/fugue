import { Separator as BaseSeparator } from "@base-ui/react/separator";
import type { ComponentPropsWithoutRef } from "react";
import { cn } from "./cn";

export interface SeparatorProps extends Omit<ComponentPropsWithoutRef<typeof BaseSeparator>, "className"> {
  orientation?: "horizontal" | "vertical";
  subtle?: boolean;
  className?: string;
}

/**
 * 1px hairline divider (§6.25) backed by Base UI Separator.
 */
export function Separator({ orientation = "horizontal", subtle = false, className, ...props }: SeparatorProps) {
  return (
    <BaseSeparator
      orientation={orientation}
      className={cn(
        "shrink-0",
        subtle ? "bg-border-subtle" : "bg-border",
        orientation === "horizontal" ? "h-[var(--hairline)] w-full" : "h-full w-[var(--hairline)]",
        className,
      )}
      {...props}
    />
  );
}
