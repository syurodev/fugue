import type { ReactNode } from "react";
import { Banner } from "./Banner";
import { cn } from "./cn";
import { ScrollArea } from "./ScrollArea";
import { Spinner } from "./Spinner";

export type SlotLayoutMode = "centered" | "full" | "flush";
export type SlotScrollMode = "auto" | "virtual";

export function slotBodyClass(layout: SlotLayoutMode): string {
  if (layout === "centered") return "mx-auto w-full max-w-[760px] px-4 py-4";
  if (layout === "full") return "w-full p-4";
  return "h-full w-full p-0";
}

export function slotFooterClass(layout: SlotLayoutMode): string {
  if (layout === "centered") return "mx-auto w-full max-w-[760px] px-4 pt-2 pb-4";
  if (layout === "full") return "w-full px-4 pt-2 pb-4";
  return "w-full p-0";
}

export interface EmptyStateProps {
  icon?: ReactNode;
  title: string;
  description?: string;
  action?: ReactNode;
  testId?: string;
  className?: string;
}

/**
 * Centered empty state for slots, lists, and panels.
 */
export function EmptyState({ icon, title, description, action, testId, className }: EmptyStateProps) {
  return (
    <div data-part="empty-state" data-testid={testId} className={cn("flex flex-1 flex-col items-center justify-center gap-3 p-6 text-center", className)}>
      {icon ? <div className="flex size-9 items-center justify-center rounded-full bg-fill-soft text-icon-muted">{icon}</div> : null}
      <div className="flex max-w-[340px] flex-col gap-1">
        <h3 className="text-title text-fg">{title}</h3>
        {description ? <p className="text-small text-fg-muted">{description}</p> : null}
      </div>
      {action ? <div className="flex flex-wrap items-center justify-center gap-2 pt-1">{action}</div> : null}
    </div>
  );
}

export interface PanelCardProps {
  title?: ReactNode;
  description?: ReactNode;
  actions?: ReactNode;
  children?: ReactNode;
  className?: string;
}

/**
 * Rounded surface card inside slots (`rounded-xl border border-border-subtle bg-surface-base p-4`).
 */
export function PanelCard({ title, description, actions, children, className }: PanelCardProps) {
  return (
    <section data-part="panel-card" className={cn("flex flex-col gap-3 rounded-xl border border-border-subtle bg-surface-base p-4", className)}>
      {title || description || actions ? (
        <div className="flex items-start justify-between gap-3">
          <div className="flex min-w-0 flex-1 flex-col gap-0.5">
            {title ? <div className="text-label text-fg">{title}</div> : null}
            {description ? <div className="text-small text-fg-muted">{description}</div> : null}
          </div>
          {actions ? <div className="flex shrink-0 items-center gap-1">{actions}</div> : null}
        </div>
      ) : null}
      {children}
    </section>
  );
}

/**
 * What the app frame owns about a slot: the header's identity and buttons, the accessible name,
 * the test id and the active state. The frame builds it; a module passes it through unchanged.
 */
export interface SlotChrome {
  readonly ariaLabel: string;
  readonly testId: string;
  readonly active: boolean;
  /** Called on pointer down and on focus entering the slot. */
  readonly onActivate: () => void;
  readonly icon: ReactNode;
  readonly title: string;
  readonly badge?: ReactNode;
  readonly subtitle?: string;
  /** The frame's header buttons (split, maximize, arrange menu, close). */
  readonly actions: ReactNode;
}

export interface SlotContainerProps {
  chrome: SlotChrome;
  /** Module buttons on the header, between the title block and the frame's buttons. */
  headerExtras?: ReactNode;
  banner?: ReactNode;
  footer?: ReactNode;
  children?: ReactNode;
  layout?: SlotLayoutMode;
  scroll?: SlotScrollMode;
  loading?: boolean;
  error?: string | null;
  onRetry?: () => void;
  empty?: boolean;
  emptyProps?: EmptyStateProps;
  className?: string;
}

/**
 * Canonical slot island (`rounded-xl border bg-canvas-bg`) with header, banner, body, footer, and shared states.
 */
export function SlotContainer({
  chrome,
  headerExtras,
  banner,
  footer,
  children,
  layout = "centered",
  scroll = "auto",
  loading = false,
  error = null,
  onRetry,
  empty = false,
  emptyProps,
  className,
}: SlotContainerProps) {
  const renderStateBody = () => {
    if (loading) {
      return (
        <div className="flex flex-1 items-center justify-center p-6">
          <Spinner size="md" label="Loading" />
        </div>
      );
    }
    if (error) {
      return (
        <div className={slotBodyClass(layout)}>
          <Banner kind="danger" message={error} actionLabel={onRetry ? "Retry" : undefined} onAction={onRetry} />
        </div>
      );
    }
    if (empty && emptyProps) {
      return <EmptyState {...emptyProps} />;
    }
    if (scroll === "virtual") {
      return <div className="flex min-h-0 min-w-0 flex-1 flex-col">{children}</div>;
    }
    return (
      <ScrollArea className="min-h-0 min-w-0 flex-1">
        <div className={cn("min-w-0", slotBodyClass(layout))}>{children}</div>
      </ScrollArea>
    );
  };

  return (
    <section
      aria-label={chrome.ariaLabel}
      data-part="slot-container"
      data-layout={layout}
      data-scroll={scroll}
      data-testid={chrome.testId}
      data-slot-active={chrome.active ? "true" : "false"}
      onPointerDown={chrome.onActivate}
      onFocus={chrome.onActivate}
      className={cn(
        "flex h-full min-h-0 w-full min-w-0 flex-col overflow-hidden rounded-xl border border-border-subtle bg-canvas-bg transition-colors duration-[var(--duration-snappy)]",
        className,
      )}
    >
      <header data-part="slot-header" className="flex h-10 shrink-0 items-center justify-between gap-2 border-b border-border-subtle px-4 select-none">
        <div className="flex min-w-0 flex-1 items-center gap-2">
          {chrome.icon}
          <h2 className="truncate text-small font-medium text-fg">{chrome.title}</h2>
          {chrome.badge}
          {chrome.subtitle ? <span className="hidden truncate text-caption text-fg-subtle lg:inline">{chrome.subtitle}</span> : null}
        </div>
        {headerExtras}
        <div className="flex shrink-0 items-center gap-0.5">{chrome.actions}</div>
      </header>

      {banner ? (
        <div data-part="slot-banner" className="shrink-0 px-4 pt-3">
          {banner}
        </div>
      ) : null}

      <div data-part="slot-body" className="flex min-h-0 min-w-0 flex-1 flex-col">
        {renderStateBody()}
      </div>

      {footer ? (
        <footer data-part="slot-footer" className="shrink-0">
          <div className={slotFooterClass(layout)}>{footer}</div>
        </footer>
      ) : null}
    </section>
  );
}
