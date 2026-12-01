import { LoaderCircle } from "lucide-react";
import { cn } from "./cn";
import type { ControlSize } from "./tokens";

export interface SpinnerProps {
  /** Visual size token matching icon sizes (xs=12, sm=14, md=16, lg=20). */
  size?: ControlSize;
  /** Accessible label for standalone spinners; omit when decorative inside a busy control. */
  label?: string;
  className?: string;
}

const SIZE_CLASSES: Record<ControlSize, string> = {
  xs: "size-[var(--icon-xs)]",
  sm: "size-[var(--icon-sm)]",
  md: "size-[var(--icon-md)]",
  lg: "size-[var(--icon-lg)]",
};

const STROKE_WIDTH: Record<ControlSize, number> = {
  xs: 1.5,
  sm: 1.5,
  md: 1.75,
  lg: 1.75,
};

export function Spinner({ size = "md", label, className }: SpinnerProps) {
  return (
    <LoaderCircle
      role={label ? "status" : undefined}
      aria-label={label}
      aria-hidden={label ? undefined : true}
      strokeWidth={STROKE_WIDTH[size]}
      className={cn("shrink-0 animate-spin motion-reduce:animate-none", SIZE_CLASSES[size], className)}
    />
  );
}
