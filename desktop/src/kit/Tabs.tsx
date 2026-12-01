import { Tabs as BaseTabs } from "@base-ui/react/tabs";
import type { ReactNode } from "react";
import { createContext, useContext } from "react";
import { cn } from "./cn";

export type TabsVariant = "document" | "mode";

const TabsVariantContext = createContext<TabsVariant>("document");

export interface TabsProps {
  value?: string;
  defaultValue?: string;
  onValueChange?: (value: string) => void;
  variant?: TabsVariant;
  orientation?: "horizontal" | "vertical";
  children: ReactNode;
  className?: string;
}

/**
 * Tabbed navigation (§6.22) backed by Base UI Tabs with document and mode (segmented) variants.
 */
export function Tabs({ value, defaultValue, onValueChange, variant = "document", orientation = "horizontal", children, className }: TabsProps) {
  return (
    <TabsVariantContext.Provider value={variant}>
      <BaseTabs.Root
        value={value}
        defaultValue={defaultValue}
        orientation={orientation}
        onValueChange={(next) => {
          if (typeof next === "string") onValueChange?.(next);
        }}
        className={cn("flex flex-col", className)}
      >
        {children}
      </BaseTabs.Root>
    </TabsVariantContext.Provider>
  );
}

export interface TabsListProps {
  children: ReactNode;
  className?: string;
}

export function TabsList({ children, className }: TabsListProps) {
  const variant = useContext(TabsVariantContext);

  return (
    <BaseTabs.List
      className={cn(
        "relative flex items-center",
        variant === "mode" ? "w-fit gap-xxs rounded-md bg-fill-soft p-xxs" : "h-[var(--tab-height)] gap-xs border-b border-border",
        className,
      )}
    >
      {children}
      <BaseTabs.Indicator
        className={cn(
          "pointer-events-none absolute transition-[left,width,transform] duration-[var(--duration-snappy)] ease-[var(--ease-snappy)]",
          "left-[var(--active-tab-left)] w-[var(--active-tab-width)]",
          variant === "mode" ? "top-xxs bottom-xxs z-0 rounded-sm bg-canvas-bg shadow-xs" : "bottom-0 z-10 h-[var(--focus-stroke)] bg-action",
        )}
      />
    </BaseTabs.List>
  );
}

export interface TabsTabProps {
  value: string;
  icon?: ReactNode;
  dirty?: boolean;
  disabled?: boolean;
  children: ReactNode;
  className?: string;
}

export function TabsTab({ value, icon, dirty = false, disabled = false, children, className }: TabsTabProps) {
  const variant = useContext(TabsVariantContext);

  return (
    <BaseTabs.Tab
      value={value}
      disabled={disabled}
      className={cn(
        "kit-focus-ring relative z-10 inline-flex shrink-0 cursor-pointer items-center gap-xs select-none transition-colors",
        "duration-[var(--duration-snappy)] whitespace-nowrap outline-none",
        "disabled:cursor-not-allowed disabled:opacity-[var(--opacity-disabled)]",
        "data-[disabled]:cursor-not-allowed data-[disabled]:opacity-[var(--opacity-disabled)]",
        variant === "mode"
          ? "h-[var(--control-xs)] rounded-sm px-md text-small font-medium text-fg-muted hover:text-fg data-[active]:text-fg"
          : "h-[var(--tab-height)] rounded-t-sm px-lg text-label text-fg-muted hover:bg-hover-wash hover:text-fg data-[active]:text-fg",
        className,
      )}
    >
      {icon ? <span className="inline-flex shrink-0 items-center text-icon-muted">{icon}</span> : null}
      <span>{children}</span>
      {dirty ? (
        <>
          <span aria-hidden="true" title="Unsaved changes" className="size-[var(--space-sm)] rounded-full bg-status-info" />
          <span className="sr-only">(unsaved)</span>
        </>
      ) : null}
    </BaseTabs.Tab>
  );
}

export interface TabsPanelProps {
  value: string;
  children: ReactNode;
  className?: string;
}

export function TabsPanel({ value, children, className }: TabsPanelProps) {
  return (
    <BaseTabs.Panel value={value} className={cn("kit-focus-ring pt-lg outline-none", className)}>
      {children}
    </BaseTabs.Panel>
  );
}
