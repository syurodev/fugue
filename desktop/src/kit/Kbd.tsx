import type { ReactNode } from "react";
import { cn } from "./cn";

export interface KbdProps {
  children: ReactNode;
  className?: string;
}

/**
 * Compact keyboard shortcut cap (§6.31): SurfaceTinted + BorderSubtle + monospace small text.
 */
export function Kbd({ children, className }: KbdProps) {
  return (
    <kbd
      className={cn(
        "inline-flex items-center justify-center rounded-xs border border-border-subtle bg-surface-tinted px-xs py-px font-mono text-code-small text-fg-muted select-none",
        className,
      )}
    >
      {children}
    </kbd>
  );
}
