import { Dialog as BaseDialog } from "@base-ui/react/dialog";
import type { ReactNode } from "react";
import { cn } from "./cn";

export interface CommandDialogProps {
  readonly open: boolean;
  readonly onOpenChange: (open: boolean) => void;
  /** Read by assistive technology only: the palette draws no title. */
  readonly title: string;
  readonly description?: string;
  readonly className?: string;
  /** A `Command` (cmdk) with its input and list. */
  readonly children: ReactNode;
}

/**
 * A command palette surface: a modal Base UI dialog near the top of the window that holds a `Command`. It is the
 * shadcn `CommandDialog` rebuilt on the kit's own overlay layers, because the shadcn `dialog` it depends on would
 * collide with the kit's `Dialog` (same file name on a case-insensitive disk, and a different API).
 */
export function CommandDialog({ open, onOpenChange, title, description, className, children }: CommandDialogProps) {
  return (
    <BaseDialog.Root open={open} onOpenChange={(next) => onOpenChange(next)}>
      <BaseDialog.Portal>
        <BaseDialog.Backdrop
          className={cn(
            "fixed inset-0 z-backdrop bg-scrim transition-opacity duration-[var(--duration-smooth)]",
            "data-[starting-style]:opacity-0 data-[ending-style]:opacity-0",
          )}
        />
        <BaseDialog.Popup
          data-part="command-dialog"
          className={cn(
            "fixed top-[16vh] left-1/2 z-popup flex max-h-[70vh] w-[min(calc(100vw-var(--space-xxl)),36rem)] -translate-x-1/2 flex-col overflow-hidden",
            "rounded-xl border border-border-subtle bg-surface-base shadow-float outline-none",
            "transition-[opacity,transform] duration-[var(--duration-snappy)] ease-[var(--ease-snappy)]",
            "data-[starting-style]:scale-95 data-[starting-style]:opacity-0 data-[ending-style]:scale-95 data-[ending-style]:opacity-0",
            className,
          )}
        >
          <BaseDialog.Title className="sr-only">{title}</BaseDialog.Title>
          {description ? <BaseDialog.Description className="sr-only">{description}</BaseDialog.Description> : null}
          {children}
        </BaseDialog.Popup>
      </BaseDialog.Portal>
    </BaseDialog.Root>
  );
}
