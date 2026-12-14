import type { ReactNode } from "react";
import { cn } from "./cn";
import { ScrollArea } from "./ScrollArea";
import { Tooltip } from "./Tooltip";

export type SidebarScrollMode = "auto" | "virtual";

export interface SidebarShellProps {
  header?: ReactNode;
  toolbar?: ReactNode;
  footer?: ReactNode;
  scroll?: SidebarScrollMode;
  children?: ReactNode;
  ariaLabel?: string;
  className?: string;
}

/**
 * Canonical collapsible sidebar island (as wide as the shell sizes it, `rounded-xl`, `bg-canvas-bg`).
 */
export function SidebarShell({ header, toolbar, footer, scroll = "auto", children, ariaLabel = "Sidebar", className }: SidebarShellProps) {
  return (
    <aside
      aria-label={ariaLabel}
      data-part="sidebar-shell"
      data-testid="app-sidebar"
      className={cn("flex h-full min-h-0 w-full min-w-0 flex-col overflow-hidden rounded-xl border border-border-subtle bg-canvas-bg", className)}
    >
      {header ? (
        <div data-part="sidebar-header" className="flex h-10 shrink-0 items-center justify-between border-b border-border-subtle px-3">
          {header}
        </div>
      ) : null}

      {toolbar ? (
        <div data-part="sidebar-toolbar" className="flex shrink-0 flex-col gap-2 px-3 pt-3 pb-2">
          {toolbar}
        </div>
      ) : null}

      {scroll === "virtual" ? (
        <div data-part="sidebar-body" className="flex min-h-0 flex-1 flex-col overflow-hidden">
          {children}
        </div>
      ) : (
        <ScrollArea className="min-h-0 flex-1" viewportClassName="overflow-x-hidden">
          <div data-part="sidebar-body" className="box-border flex w-full min-w-0 flex-col gap-2 px-3 py-2">
            {children}
          </div>
        </ScrollArea>
      )}

      {footer ? (
        <div data-part="sidebar-footer" className="shrink-0 border-t border-border-subtle px-3 py-2">
          {footer}
        </div>
      ) : null}
    </aside>
  );
}

export interface SidebarSectionProps {
  label?: ReactNode;
  actions?: ReactNode;
  children?: ReactNode;
  className?: string;
}

/**
 * Grouped section inside SidebarShell with `px-2 py-1 text-caption` group header.
 */
export function SidebarSection({ label, actions, children, className }: SidebarSectionProps) {
  return (
    <section data-part="sidebar-section" className={cn("flex w-full min-w-0 flex-col gap-0.5", className)}>
      {label || actions ? (
        <div
          data-part="sidebar-section-header"
          className="group/ws flex min-w-0 items-center justify-between gap-1 px-2 py-1 text-caption font-medium text-fg-subtle"
        >
          <div className="min-w-0 flex-1 truncate">{label}</div>
          {actions ? <div className="flex shrink-0 items-center gap-0.5">{actions}</div> : null}
        </div>
      ) : null}
      <div className="flex min-w-0 flex-col gap-0.5">{children}</div>
    </section>
  );
}

export interface SidebarItemProps {
  icon?: ReactNode;
  label: ReactNode;
  secondary?: ReactNode;
  trailing?: ReactNode;
  selected?: boolean;
  disabled?: boolean;
  onClick?: (event: React.MouseEvent<HTMLButtonElement>) => void;
  className?: string;
  /** Full text shown on hover when the label is cut off by the row's width. */
  tooltip?: string;
}

/**
 * Interactive row inside SidebarShell (`min-h-8 px-2.5 rounded-md gap-2`).
 */
export function SidebarItem({ icon, label, secondary, trailing, selected = false, disabled = false, onClick, className, tooltip }: SidebarItemProps) {
  const row = (
    <button
      type="button"
      data-part="sidebar-item"
      disabled={disabled}
      aria-current={selected ? "true" : undefined}
      onClick={onClick}
      className={cn(
        "kit-focus-ring flex min-h-8 w-full cursor-pointer items-center justify-between gap-2 rounded-md px-2.5 py-1 text-left transition-colors duration-[var(--duration-snappy)]",
        selected ? "bg-selected-wash" : "hover:bg-hover-wash active:bg-pressed-wash",
        disabled && "cursor-not-allowed opacity-[var(--opacity-disabled)]",
        className,
      )}
    >
      <span className="flex min-w-0 flex-1 items-center gap-2">
        {icon ? <span className="inline-flex shrink-0 items-center text-icon-muted">{icon}</span> : null}
        <span className="flex min-w-0 flex-1 flex-col">
          <span className="truncate text-body text-fg">{label}</span>
          {secondary ? <span className="truncate text-caption text-fg-muted">{secondary}</span> : null}
        </span>
      </span>
      {trailing ? <span className="inline-flex shrink-0 items-center">{trailing}</span> : null}
    </button>
  );
  return tooltip ? (
    <Tooltip content={tooltip} side="right">
      {row}
    </Tooltip>
  ) : (
    row
  );
}
