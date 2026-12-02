import { Menu as BaseMenu } from "@base-ui/react/menu";
import { Check, ChevronRight } from "lucide-react";
import type { ComponentPropsWithoutRef, ReactElement, ReactNode } from "react";
import { cn } from "./cn";
import { Kbd } from "./Kbd";

export interface MenuProps {
  open?: boolean;
  defaultOpen?: boolean;
  onOpenChange?: (open: boolean) => void;
  trigger: ReactElement;
  side?: "top" | "bottom" | "left" | "right";
  align?: "start" | "center" | "end";
  sideOffset?: number;
  children: ReactNode;
  className?: string;
}

/**
 * Floating action menu (§6.15) backed by Base UI Menu on SurfaceRaised + BorderSubtle + ElevationFloat.
 */
export function Menu({ open, defaultOpen, onOpenChange, trigger, side = "bottom", align = "start", sideOffset = 6, children, className }: MenuProps) {
  return (
    <BaseMenu.Root open={open} defaultOpen={defaultOpen} onOpenChange={(next) => onOpenChange?.(next)}>
      <BaseMenu.Trigger render={trigger} />
      <BaseMenu.Portal>
        <BaseMenu.Positioner side={side} align={align} sideOffset={sideOffset} className="z-popup outline-none">
          <BaseMenu.Popup
            className={cn(
              "min-w-[var(--menu-min-w)] rounded-md border border-border-subtle bg-surface-raised p-xs shadow-float outline-none",
              "origin-[var(--transform-origin)] transition-[opacity,transform] duration-[var(--duration-snappy)] ease-[var(--ease-snappy)]",
              "data-[starting-style]:scale-95 data-[starting-style]:opacity-0 data-[ending-style]:scale-95 data-[ending-style]:opacity-0",
              className,
            )}
          >
            {children}
          </BaseMenu.Popup>
        </BaseMenu.Positioner>
      </BaseMenu.Portal>
    </BaseMenu.Root>
  );
}

export interface MenuItemProps extends Omit<ComponentPropsWithoutRef<typeof BaseMenu.Item>, "children" | "className"> {
  children: ReactNode;
  icon?: ReactNode;
  shortcut?: string;
  danger?: boolean;
  className?: string;
}

const ITEM_BASE =
  "flex min-h-[var(--row-height)] w-full cursor-pointer items-center justify-between gap-md rounded-sm px-md text-body outline-none select-none data-[highlighted]:bg-hover-wash data-[disabled]:cursor-not-allowed data-[disabled]:opacity-[var(--opacity-disabled)]";

export function MenuItem({ children, icon, shortcut, danger = false, className, ...props }: MenuItemProps) {
  return (
    <BaseMenu.Item className={cn(ITEM_BASE, danger ? "text-status-danger" : "text-fg", className)} {...props}>
      <span className="flex min-w-0 items-center gap-md">
        {icon ? <span className={cn("inline-flex shrink-0 items-center", danger ? "text-status-danger" : "text-icon-muted")}>{icon}</span> : null}
        <span className="truncate">{children}</span>
      </span>
      {shortcut ? <Kbd className="ml-lg">{shortcut}</Kbd> : null}
    </BaseMenu.Item>
  );
}

export interface MenuCheckboxItemProps extends Omit<ComponentPropsWithoutRef<typeof BaseMenu.CheckboxItem>, "children" | "className"> {
  children: ReactNode;
  shortcut?: string;
  className?: string;
}

export function MenuCheckboxItem({ children, shortcut, className, ...props }: MenuCheckboxItemProps) {
  return (
    <BaseMenu.CheckboxItem className={cn(ITEM_BASE, "text-fg", className)} {...props}>
      <span className="flex min-w-0 items-center gap-md">
        <span className="inline-flex size-[var(--icon-sm)] shrink-0 items-center justify-center">
          <BaseMenu.CheckboxItemIndicator>
            <Check className="size-[var(--icon-sm)] text-fg" strokeWidth={1.75} aria-hidden />
          </BaseMenu.CheckboxItemIndicator>
        </span>
        <span className="truncate">{children}</span>
      </span>
      {shortcut ? <Kbd className="ml-lg">{shortcut}</Kbd> : null}
    </BaseMenu.CheckboxItem>
  );
}

export function MenuRadioGroup(props: ComponentPropsWithoutRef<typeof BaseMenu.RadioGroup>) {
  return <BaseMenu.RadioGroup {...props} />;
}

export interface MenuRadioItemProps extends Omit<ComponentPropsWithoutRef<typeof BaseMenu.RadioItem>, "children" | "className"> {
  children: ReactNode;
  className?: string;
}

export function MenuRadioItem({ children, className, ...props }: MenuRadioItemProps) {
  return (
    <BaseMenu.RadioItem className={cn(ITEM_BASE, "text-fg", className)} {...props}>
      <span className="flex min-w-0 items-center gap-md">
        <span className="inline-flex size-[var(--icon-sm)] shrink-0 items-center justify-center">
          <BaseMenu.RadioItemIndicator>
            <span className="size-[var(--space-sm)] rounded-full bg-fg" />
          </BaseMenu.RadioItemIndicator>
        </span>
        <span className="truncate">{children}</span>
      </span>
    </BaseMenu.RadioItem>
  );
}

export function MenuSeparator({ className }: { className?: string }) {
  return <BaseMenu.Separator className={cn("my-xs h-[var(--hairline)] bg-border-subtle", className)} />;
}

export function MenuGroup({ children, className }: { children: ReactNode; className?: string }) {
  return <BaseMenu.Group className={className}>{children}</BaseMenu.Group>;
}

export function MenuGroupLabel({ children, className }: { children: ReactNode; className?: string }) {
  return <BaseMenu.GroupLabel className={cn("px-md py-xs text-caption text-fg-subtle select-none", className)}>{children}</BaseMenu.GroupLabel>;
}

export interface MenuSubmenuProps {
  label: string;
  icon?: ReactNode;
  disabled?: boolean;
  children: ReactNode;
}

export function MenuSubmenu({ label, icon, disabled = false, children }: MenuSubmenuProps) {
  return (
    <BaseMenu.SubmenuRoot>
      <BaseMenu.SubmenuTrigger disabled={disabled} className={cn(ITEM_BASE, "text-fg")}>
        <span className="flex min-w-0 items-center gap-md">
          {icon ? <span className="inline-flex shrink-0 items-center text-icon-muted">{icon}</span> : null}
          <span className="truncate">{label}</span>
        </span>
        <ChevronRight className="size-[var(--icon-sm)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
      </BaseMenu.SubmenuTrigger>
      <BaseMenu.Portal>
        <BaseMenu.Positioner sideOffset={4} alignOffset={-4} className="z-popup outline-none">
          <BaseMenu.Popup className={cn("min-w-[var(--menu-min-w)] rounded-md border border-border-subtle bg-surface-raised p-xs shadow-float outline-none")}>
            {children}
          </BaseMenu.Popup>
        </BaseMenu.Positioner>
      </BaseMenu.Portal>
    </BaseMenu.SubmenuRoot>
  );
}
