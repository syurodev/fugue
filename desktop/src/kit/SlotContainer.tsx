import { type CSSProperties, createContext, type ReactNode, type PointerEvent as ReactPointerEvent, use, useLayoutEffect, useRef, useState } from "react";
import { Banner } from "./Banner";
import { cn } from "./cn";
import { ScrollArea } from "./ScrollArea";
import { Spinner } from "./Spinner";
import { Tooltip } from "./Tooltip";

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

export type SlotFooterPlacement = "flow" | "overlay";

/** The body-scoped CSS variable that carries an overlay footer's measured height. */
export const SLOT_FOOTER_HEIGHT_VAR = "--slot-footer-h";

const SlotFooterHeightContext = createContext(0);

/** Height in px of the overlay footer of the enclosing slot body, `0` for a flow footer or none. */
export function useSlotFooterHeight(): number {
  return use(SlotFooterHeightContext);
}

type ResizeObserverCtor = new (callback: ResizeObserverCallback) => Pick<ResizeObserver, "observe" | "disconnect">;

/**
 * Reports an element's border-box height now and after every resize; returns the stop function.
 * The observer constructor is a parameter so tests can drive it.
 */
export function observeBlockSize(
  el: HTMLElement,
  onChange: (height: number) => void,
  Observer: ResizeObserverCtor | undefined = globalThis.ResizeObserver,
): () => void {
  onChange(el.offsetHeight);
  if (!Observer) return () => {};
  const observer = new Observer((entries) => {
    const entry = entries[entries.length - 1];
    onChange(entry?.borderBoxSize?.[0]?.blockSize ?? el.offsetHeight);
  });
  observer.observe(el);
  return () => observer.disconnect();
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
        <div className="flex flex-wrap items-start justify-between gap-3">
          <div className="flex min-w-[min(160px,100%)] flex-1 flex-col gap-0.5">
            {title ? <div className="text-label text-fg">{title}</div> : null}
            {description ? <div className="text-small text-fg-muted">{description}</div> : null}
          </div>
          {actions ? <div className="flex shrink-0 flex-wrap items-center gap-1">{actions}</div> : null}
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
  /**
   * `view-transition-name` for the frame's slot grid layout animations (FUG-190). Standalone slot
   * usages outside the grid leave it undefined, so they never join a view transition.
   */
  readonly viewTransitionName?: string;
  readonly active: boolean;
  /** Called on pointer down and on focus entering the slot. */
  readonly onActivate: () => void;
  readonly icon: ReactNode;
  readonly title: string;
  readonly badge?: ReactNode;
  readonly subtitle?: string;
  /** The frame's header buttons (split, maximize, arrange menu, close). */
  readonly actions: ReactNode;
  /** True when this slot may be dragged by its header to reorder/swap in the grid. */
  readonly draggable?: boolean;
  /** Frame pointer-down handler attached to the slot header for drag-to-reorder. */
  readonly onHeaderPointerDown?: (event: ReactPointerEvent<HTMLElement>) => void;
}

export interface SlotContainerProps {
  chrome: SlotChrome;
  /** Module buttons on the header, between the title block and the frame's buttons. */
  headerExtras?: ReactNode;
  banner?: ReactNode;
  footer?: ReactNode;
  /**
   * `flow` (default) puts the footer below the body. `overlay` floats it over the body's bottom edge:
   * content runs underneath, and the footer's height is published as `--slot-footer-h` on the body.
   */
  footerPlacement?: SlotFooterPlacement;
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
  footerPlacement = "flow",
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
  const overlay = footerPlacement === "overlay" && Boolean(footer);
  const footerRef = useRef<HTMLElement | null>(null);
  const [footerHeight, setFooterHeight] = useState(0);
  useLayoutEffect(() => {
    const el = footerRef.current;
    if (!overlay || !el) {
      setFooterHeight(0);
      return;
    }
    return observeBlockSize(el, setFooterHeight);
  }, [overlay]);

  // States that do not scroll under the footer keep their content clear of it.
  const clearFooter = (node: ReactNode) => (overlay ? <div className="flex min-h-0 min-w-0 flex-1 flex-col pb-[var(--slot-footer-h,0px)]">{node}</div> : node);

  const renderStateBody = () => {
    if (loading) {
      return clearFooter(
        <div className="flex flex-1 items-center justify-center p-6">
          <Spinner size="md" label="Loading" />
        </div>,
      );
    }
    if (error) {
      return clearFooter(
        <div className={slotBodyClass(layout)}>
          <Banner kind="danger" message={error} actionLabel={onRetry ? "Retry" : undefined} onAction={onRetry} />
        </div>,
      );
    }
    if (empty && emptyProps) {
      return clearFooter(<EmptyState {...emptyProps} />);
    }
    if (scroll === "virtual") {
      return <div className="flex min-h-0 min-w-0 flex-1 flex-col">{children}</div>;
    }
    return clearFooter(
      <ScrollArea className="min-h-0 min-w-0 flex-1">
        <div className={cn("min-w-0", slotBodyClass(layout))}>{children}</div>
      </ScrollArea>,
    );
  };

  return (
    <section
      aria-label={chrome.ariaLabel}
      data-part="slot-container"
      data-layout={layout}
      data-scroll={scroll}
      data-footer-placement={overlay ? "overlay" : "flow"}
      data-testid={chrome.testId}
      data-slot-active={chrome.active ? "true" : "false"}
      onPointerDown={chrome.onActivate}
      onFocus={chrome.onActivate}
      style={chrome.viewTransitionName ? { viewTransitionName: chrome.viewTransitionName } : undefined}
      className={cn(
        "flex h-full min-h-0 w-full min-w-0 flex-col overflow-hidden rounded-xl border border-border-subtle bg-canvas-bg transition-colors duration-[var(--duration-snappy)]",
        className,
      )}
    >
      <header
        data-part="slot-header"
        data-slot-draggable={chrome.draggable ? "true" : "false"}
        onPointerDown={chrome.onHeaderPointerDown}
        className={cn(
          "flex h-10 shrink-0 items-center justify-between gap-2 border-b border-border-subtle px-4 select-none",
          chrome.draggable && "cursor-grab active:cursor-grabbing",
        )}
      >
        <div className="flex min-w-0 flex-1 items-center gap-2">
          {chrome.icon}
          <Tooltip content={chrome.title} side="bottom">
            <h2 className="truncate text-small font-medium text-fg">{chrome.title}</h2>
          </Tooltip>
          {chrome.badge}
          {chrome.subtitle ? <span className="hidden truncate text-caption text-fg-subtle lg:inline">{chrome.subtitle}</span> : null}
        </div>
        {headerExtras}
        <div className="flex shrink-0 items-center gap-0.5">{chrome.actions}</div>
      </header>

      {banner ? (
        <div data-part="slot-banner" className={cn("min-h-0 max-h-[45%] overflow-y-auto", overlay ? "shrink" : "shrink-0", "px-4 pt-3 pb-3")}>
          {banner}
        </div>
      ) : null}

      <div
        data-part="slot-body"
        className={cn("flex min-h-0 min-w-0 flex-1 flex-col", overlay && "relative")}
        style={
          overlay
            ? ({
                [SLOT_FOOTER_HEIGHT_VAR]: `${footerHeight}px`,
                ...(footerHeight > 0 ? { minHeight: `${footerHeight}px` } : {}),
              } as CSSProperties)
            : undefined
        }
      >
        <SlotFooterHeightContext value={overlay ? footerHeight : 0}>{renderStateBody()}</SlotFooterHeightContext>
        {overlay ? (
          <footer ref={footerRef} data-part="slot-footer" className="pointer-events-none absolute inset-x-0 bottom-0 z-sticky">
            <div className={slotFooterClass(layout)}>
              <div className="pointer-events-auto">{footer}</div>
            </div>
          </footer>
        ) : null}
      </div>

      {footer && !overlay ? (
        <footer data-part="slot-footer" className="shrink-0">
          <div className={slotFooterClass(layout)}>{footer}</div>
        </footer>
      ) : null}
    </section>
  );
}
