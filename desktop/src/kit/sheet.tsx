import { Dialog as SheetPrimitive } from "@base-ui/react/dialog";
import { X } from "lucide-react";
import type { ComponentProps } from "react";
import { cn } from "./cn";
import { IconButton } from "./IconButton";

// shadcn base-nova `sheet` on the kit's tokens: a panel that slides in from an edge over a light scrim, backed by Base UI Dialog.
function Sheet(props: SheetPrimitive.Root.Props) {
  return <SheetPrimitive.Root data-slot="sheet" {...props} />;
}

function SheetClose(props: SheetPrimitive.Close.Props) {
  return <SheetPrimitive.Close data-slot="sheet-close" {...props} />;
}

function SheetContent({ className, children, ...props }: SheetPrimitive.Popup.Props) {
  return (
    <SheetPrimitive.Portal data-slot="sheet-portal">
      <SheetPrimitive.Backdrop
        data-slot="sheet-overlay"
        className="fixed inset-0 z-backdrop bg-scrim transition-opacity duration-[var(--duration-smooth)] data-[ending-style]:opacity-0 data-[starting-style]:opacity-0"
      />
      <SheetPrimitive.Popup
        data-slot="sheet-content"
        className={cn(
          "fixed inset-y-0 right-0 z-popup flex h-full w-[min(26rem,calc(100vw-var(--space-xxl)))] flex-col gap-md border-l border-border-subtle bg-surface-base shadow-float outline-none",
          "transition-[opacity,transform] duration-[var(--duration-snappy)] ease-[var(--ease-snappy)]",
          "data-[ending-style]:translate-x-10 data-[ending-style]:opacity-0 data-[starting-style]:translate-x-10 data-[starting-style]:opacity-0",
          className,
        )}
        {...props}
      >
        {children}
      </SheetPrimitive.Popup>
    </SheetPrimitive.Portal>
  );
}

function SheetHeader({ className, ...props }: ComponentProps<"div">) {
  return <div data-slot="sheet-header" className={cn("flex items-start gap-sm px-lg pt-lg", className)} {...props} />;
}

function SheetFooter({ className, ...props }: ComponentProps<"div">) {
  return <div data-slot="sheet-footer" className={cn("mt-auto flex gap-sm px-lg pb-lg", className)} {...props} />;
}

function SheetTitle({ className, ...props }: SheetPrimitive.Title.Props) {
  return <SheetPrimitive.Title data-slot="sheet-title" className={cn("text-title text-fg", className)} {...props} />;
}

function SheetDescription({ className, ...props }: SheetPrimitive.Description.Props) {
  return <SheetPrimitive.Description data-slot="sheet-description" className={cn("text-small text-fg-muted", className)} {...props} />;
}

function SheetCloseButton() {
  return (
    <SheetPrimitive.Close
      render={
        <IconButton size="xs" variant="ghost" label="Close" icon={<X className="size-[var(--icon-sm)] text-icon-muted" strokeWidth={1.5} aria-hidden />} />
      }
    />
  );
}

export { Sheet, SheetClose, SheetCloseButton, SheetContent, SheetDescription, SheetFooter, SheetHeader, SheetTitle };
