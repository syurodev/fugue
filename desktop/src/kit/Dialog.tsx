import { Dialog as BaseDialog } from "@base-ui/react/dialog";
import { X } from "lucide-react";
import { type ComponentPropsWithoutRef, type ReactElement, type ReactNode, useRef } from "react";
import { Button, type ButtonVariant } from "./Button";
import { cn } from "./cn";
import { IconButton } from "./IconButton";
import { ScrollArea } from "./ScrollArea";

export type DialogVariant = "form" | "confirm";

export function guardBusyDialogOpenChange(busy: boolean, nextOpen: boolean, cancel: () => void, onOpenChange?: (open: boolean) => void): void {
  if (busy && !nextOpen) {
    cancel();
    return;
  }
  onOpenChange?.(nextOpen);
}

export interface DialogProps {
  open?: boolean;
  defaultOpen?: boolean;
  onOpenChange?: (open: boolean) => void;
  variant?: DialogVariant;
  title: string;
  description?: string;
  trigger?: ReactElement;
  children?: ReactNode;
  primaryLabel?: string;
  primaryVariant?: ButtonVariant;
  cancelLabel?: string;
  onPrimary?: () => void;
  onCancel?: () => void;
  busy?: boolean;
  primaryDisabled?: boolean;
  footer?: ReactNode;
  /** Focus starts on Cancel, so Enter right after the dialog opens cannot confirm it (a send, an approval). */
  cancelFirst?: boolean;
  className?: string;
}

/**
 * Modal dialog (§6.17) backed by Base UI Dialog with scrim, focus trap, scrollable body, and footer actions.
 */
export function Dialog({
  open,
  defaultOpen,
  onOpenChange,
  variant = "form",
  title,
  description,
  trigger,
  children,
  primaryLabel,
  primaryVariant,
  cancelLabel = "Cancel",
  onPrimary,
  onCancel,
  busy = false,
  primaryDisabled = false,
  footer,
  cancelFirst = false,
  className,
}: DialogProps) {
  const cancelRef = useRef<HTMLButtonElement>(null);
  const resolvedPrimaryVariant: ButtonVariant = primaryVariant ?? (variant === "confirm" ? "danger" : "primary");
  const resolvedPrimaryLabel = primaryLabel ?? (variant === "confirm" ? "Confirm" : "Save");

  return (
    <BaseDialog.Root
      open={open}
      defaultOpen={defaultOpen}
      disablePointerDismissal={busy}
      onOpenChange={(next, eventDetails) => guardBusyDialogOpenChange(busy, next, () => eventDetails.cancel(), onOpenChange)}
    >
      {trigger ? <BaseDialog.Trigger render={trigger} /> : null}

      <BaseDialog.Portal>
        <BaseDialog.Backdrop
          className={cn(
            "fixed inset-0 z-backdrop bg-scrim transition-opacity duration-[var(--duration-smooth)]",
            "data-[starting-style]:opacity-0 data-[ending-style]:opacity-0",
          )}
        />
        <BaseDialog.Popup
          initialFocus={cancelFirst ? cancelRef : undefined}
          className={cn(
            "fixed top-1/2 left-1/2 z-popup flex max-h-[85vh] w-[min(calc(100vw-var(--space-xxl)),var(--dialog-w))] -translate-x-1/2 -translate-y-1/2 flex-col",
            "rounded-xl border border-border-subtle bg-surface-base shadow-float outline-none",
            "transition-[opacity,transform] duration-[var(--duration-snappy)] ease-[var(--ease-snappy)]",
            "data-[starting-style]:scale-95 data-[starting-style]:opacity-0 data-[ending-style]:scale-95 data-[ending-style]:opacity-0",
            className,
          )}
        >
          <div className="flex items-start justify-between gap-md px-xl pt-xl pb-md">
            <div className="min-w-0 flex-1">
              <BaseDialog.Title className="text-title text-fg">{title}</BaseDialog.Title>
              {description ? <BaseDialog.Description className="mt-xs text-small text-fg-muted">{description}</BaseDialog.Description> : null}
            </div>
            <BaseDialog.Close
              render={
                <IconButton
                  size="xs"
                  variant="ghost"
                  label="Close dialog"
                  disabled={busy}
                  icon={<X className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />}
                />
              }
            />
          </div>

          {children ? (
            <ScrollArea className="flex-1" viewportClassName="px-xl py-sm">
              {children}
            </ScrollArea>
          ) : null}

          <div className="flex items-center justify-end gap-md px-xl pt-md pb-xl">
            {footer ?? (
              <>
                <BaseDialog.Close
                  render={
                    <Button ref={cancelRef} variant="secondary" size="md" disabled={busy} onClick={onCancel}>
                      {cancelLabel}
                    </Button>
                  }
                />
                {onPrimary ? (
                  <Button variant={resolvedPrimaryVariant} size="md" busy={busy} disabled={primaryDisabled} onClick={onPrimary}>
                    {resolvedPrimaryLabel}
                  </Button>
                ) : null}
              </>
            )}
          </div>
        </BaseDialog.Popup>
      </BaseDialog.Portal>
    </BaseDialog.Root>
  );
}

export function DialogClose(props: ComponentPropsWithoutRef<typeof BaseDialog.Close>) {
  return <BaseDialog.Close {...props} />;
}
