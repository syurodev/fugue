import { useVirtualizer } from "@tanstack/react-virtual";
import { ArrowDown } from "lucide-react";
import { type AriaAttributes, type AriaRole, type ReactNode, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { Button } from "./Button";
import { cn } from "./cn";
import { useSlotFooterHeight } from "./SlotContainer";

export const DEFAULT_VIRTUAL_OVERSCAN = 6;
export const DEFAULT_ESTIMATE_SIZE = 72;
export const BOTTOM_FOLLOW_THRESHOLD_PX = 24;
export const REACH_START_THRESHOLD_PX = 480;
/** Context kept above a message the list scrolls to the top (ui DA-E15: 64 dp of the item before). */
export const ANCHOR_CONTEXT_PX = 64;
const ANCHOR_SETTLE_MS = 600;
/** The deadline that ends an anchor settle at once: no `now` is before it. */
export const ANCHOR_SETTLE_ENDED = 0;

/** When an anchor request first seen at `now` stops being re-applied. */
export function anchorSettleDeadline(now: number): number {
  return now + ANCHOR_SETTLE_MS;
}

/** True while a size change should re-apply the anchor request: inside the window and not ended. */
export function anchorStillSettling(settleUntil: number, now: number): boolean {
  return now <= settleUntil;
}
/** Space kept between the last row and a floating footer (`--space-xl`). */
export const FOOTER_CLEARANCE_PX = 16;

/** Padding after the last row so it can scroll clear of a floating footer of this height. */
export function footerEndPadding(footerHeight: number): number {
  return footerHeight > 0 ? footerHeight + FOOTER_CLEARANCE_PX : 0;
}

export type VirtualListLayout = "centered" | "full";

export function isAtScrollBottom(scrollTop: number, clientHeight: number, scrollHeight: number, threshold: number = BOTTOM_FOLLOW_THRESHOLD_PX): boolean {
  if (scrollHeight <= clientHeight) return true;
  return scrollHeight - (scrollTop + clientHeight) <= threshold;
}

export function nextFollowBottomState(
  prevPinned: boolean,
  scrollTop: number,
  prevScrollTop: number,
  clientHeight: number,
  scrollHeight: number,
  threshold: number = BOTTOM_FOLLOW_THRESHOLD_PX,
): boolean {
  if (scrollHeight <= clientHeight) return true;
  if (scrollTop < prevScrollTop) {
    return isAtScrollBottom(scrollTop, clientHeight, scrollHeight, 2);
  }
  if (isAtScrollBottom(scrollTop, clientHeight, scrollHeight, threshold)) {
    return true;
  }
  return prevPinned;
}

export function shouldShowLatestButton(followBottom: boolean, isPinned: boolean, itemCount: number): boolean {
  return followBottom && !isPinned && itemCount > 0;
}

/** Where the first visible item sits, so the view can keep it still when items are added above it. */
export interface ScrollAnchor {
  readonly key: string | number;
  /** How far the item's top is below the viewport top (negative when scrolled into it). */
  readonly delta: number;
}

/** True when the list grew at the front: the old first item moved down and the front key is new. */
export function prependedAbove(prevFirstKey: string | number | undefined, firstKey: string | number | undefined, prevCount: number, count: number): boolean {
  return prevFirstKey !== undefined && firstKey !== undefined && prevFirstKey !== firstKey && count > prevCount;
}

export interface AnchorRequest {
  readonly key: string | number;
  /** A new nonce asks for the scroll again, even for the same key. */
  readonly nonce: number;
}

export interface VirtualListProps<T> {
  items: readonly T[];
  renderItem: (item: T, index: number) => ReactNode;
  getItemKey?: (item: T, index: number) => string | number;
  estimateSize?: (index: number) => number;
  overscan?: number;
  layout?: VirtualListLayout;
  followBottom?: boolean;
  latestLabel?: string;
  /** Shows the way back to the bottom as a text button with this label (a pill) instead of the round arrow. */
  jumpLabel?: string;
  gapClassName?: string;
  className?: string;
  viewportClassName?: string;
  /** Replaces the inner padding of the default layouts (a sidebar list has none of a slot's gutters). */
  innerClassName?: string;
  ariaLabel?: string;
  role?: AriaRole;
  /** `aria-live` of the viewport; a `log` announces new rows unless this is `off`. */
  ariaLive?: AriaAttributes["aria-live"];
  /** Set while the last item still streams (`aria-busy` on the viewport). */
  busy?: boolean;
  /** Told when following the bottom starts or stops (the user scrolled up, or came back). */
  onPinnedChange?: (pinned: boolean) => void;
  /** The list is scrolled near its start by the user: load older items. */
  onReachStart?: () => void;
  /** The last item is out of view and still running: the Latest button shows a dot. */
  latestBusy?: boolean;
  /** Scrolls the item with this key to the top with `ANCHOR_CONTEXT_PX` above it and stops following the bottom. */
  anchorRequest?: AnchorRequest;
}

/**
 * Virtualized scroll list wrapping `@tanstack/react-virtual` with dynamic measurement,
 * `centered` / `full` layout alignment, and optional `followBottom` streaming tail behavior.
 */
export function VirtualList<T>({
  items,
  renderItem,
  getItemKey,
  estimateSize,
  overscan = DEFAULT_VIRTUAL_OVERSCAN,
  layout = "centered",
  followBottom = false,
  latestLabel = "Latest",
  jumpLabel,
  gapClassName = "pb-3",
  className,
  viewportClassName,
  innerClassName,
  ariaLabel,
  role,
  ariaLive,
  busy,
  onPinnedChange,
  onReachStart,
  latestBusy = false,
  anchorRequest,
}: VirtualListProps<T>) {
  const scrollRef = useRef<HTMLElement | null>(null);
  const endPadding = footerEndPadding(useSlotFooterHeight());
  const lastScrollTopRef = useRef(0);
  const [isPinned, setIsPinned] = useState(true);
  const anchorRef = useRef<ScrollAnchor | null>(null);
  const prevFirstKeyRef = useRef<string | number | undefined>(undefined);
  const prevCountRef = useRef(0);
  const handledAnchorRef = useRef<number | null>(null);
  const anchorUntilRef = useRef(0);
  const keyAt = useCallback(
    (index: number): string | number => {
      const item = items[index];
      return item !== undefined && getItemKey ? getItemKey(item, index) : index;
    },
    [items, getItemKey],
  );

  const virtualizer = useVirtualizer({
    count: items.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: estimateSize ?? (() => DEFAULT_ESTIMATE_SIZE),
    overscan,
    paddingEnd: endPadding,
    scrollPaddingEnd: endPadding,
    getItemKey: getItemKey
      ? (index) => {
          const item = items[index];
          return item !== undefined ? getItemKey(item, index) : index;
        }
      : undefined,
  });

  const scrollToBottom = useCallback(() => {
    // The user asked for the end: an anchor request still settling must not pull the view back up.
    anchorUntilRef.current = ANCHOR_SETTLE_ENDED;
    setIsPinned(true);
    if (items.length === 0) return;
    virtualizer.scrollToIndex(items.length - 1, { align: "end" });
  }, [items.length, virtualizer]);

  const totalSize = virtualizer.getTotalSize();

  useEffect(() => {
    onPinnedChange?.(isPinned);
  }, [isPinned, onPinnedChange]);

  useEffect(() => {
    if (!followBottom || !isPinned || items.length === 0) return;
    // `totalSize` is a dependency: a streaming last item grows without the count changing.
    if (totalSize >= 0) virtualizer.scrollToIndex(items.length - 1, { align: "end" });
  }, [followBottom, isPinned, items.length, totalSize, virtualizer]);

  // Items added above the first visible one (older history) must not move what the user reads.
  useLayoutEffect(() => {
    const firstKey = items.length > 0 ? keyAt(0) : undefined;
    const anchor = anchorRef.current;
    if (anchor && prependedAbove(prevFirstKeyRef.current, firstKey, prevCountRef.current, items.length)) {
      const index = items.findIndex((_, i) => keyAt(i) === anchor.key);
      if (index > 0) {
        const [offset] = virtualizer.getOffsetForIndex(index, "start") ?? [undefined];
        if (offset !== undefined) virtualizer.scrollToOffset(offset - anchor.delta);
      }
    }
    prevFirstKeyRef.current = firstKey;
    prevCountRef.current = items.length;
  }, [items, keyAt, virtualizer]);

  // Rows are measured after they first render, so the target's place keeps moving for a moment. The
  // request is applied again as the total size settles, until the user takes the scroll or the time is up.
  useEffect(() => {
    if (!anchorRequest) return;
    if (handledAnchorRef.current !== anchorRequest.nonce) {
      handledAnchorRef.current = anchorRequest.nonce;
      anchorUntilRef.current = anchorSettleDeadline(performance.now());
      setIsPinned(false);
    }
    if (!anchorStillSettling(anchorUntilRef.current, performance.now())) return;
    const index = items.findIndex((_, i) => keyAt(i) === anchorRequest.key);
    if (index < 0) return;
    const [offset] = virtualizer.getOffsetForIndex(index, "start") ?? [undefined];
    if (offset !== undefined && totalSize >= 0) virtualizer.scrollToOffset(Math.max(0, offset - ANCHOR_CONTEXT_PX));
  }, [anchorRequest, items, keyAt, virtualizer, totalSize]);

  // A list shorter than its viewport never scrolls, so the user cannot reach its start.
  useEffect(() => {
    const el = scrollRef.current;
    if (el && onReachStart && items.length > 0 && el.scrollHeight <= el.clientHeight) onReachStart();
  }, [onReachStart, items.length]);

  const endAnchorSettle = useCallback(() => {
    anchorUntilRef.current = ANCHOR_SETTLE_ENDED;
  }, []);

  const handleScroll = useCallback(() => {
    const el = scrollRef.current;
    if (!el) return;
    const { scrollTop, clientHeight, scrollHeight } = el;
    const prevTop = lastScrollTopRef.current;
    lastScrollTopRef.current = scrollTop;
    const first = virtualizer.getVirtualItems().find((row) => row.end > scrollTop);
    if (first) anchorRef.current = { key: keyAt(first.index), delta: first.start - scrollTop };
    if (onReachStart && scrollTop <= REACH_START_THRESHOLD_PX && scrollTop < prevTop) onReachStart();
    if (!followBottom) return;
    const next = nextFollowBottomState(isPinned, scrollTop, prevTop, clientHeight, scrollHeight);
    if (next !== isPinned) {
      setIsPinned(next);
    }
  }, [followBottom, isPinned, onReachStart, virtualizer, keyAt]);

  const virtualItems = virtualizer.getVirtualItems();
  const showLatest = shouldShowLatestButton(followBottom, isPinned, items.length);

  return (
    <div data-part="virtual-list" className={cn("relative flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden", className)}>
      <section
        ref={scrollRef}
        aria-label={ariaLabel}
        role={role}
        aria-live={ariaLive}
        aria-busy={busy || undefined}
        data-part="virtual-list-viewport"
        onScroll={handleScroll}
        onWheel={endAnchorSettle}
        onPointerDown={endAnchorSettle}
        onKeyDown={endAnchorSettle}
        onTouchStart={endAnchorSettle}
        className={cn(
          "kit-focus-ring min-h-0 min-w-0 flex-1 overflow-y-auto overscroll-contain [scrollbar-gutter:stable]",
          endPadding > 0 && "scroll-fade-b scroll-fade-b-4",
          // Feather the bottom edge right at the floating footer so transcript lines run behind it cleanly.
          endPadding > 0 && "[--scroll-fade-b-offset:var(--slot-footer-h,0px)]",
          viewportClassName,
        )}
      >
        <div
          data-part="virtual-list-inner"
          className={cn(layout === "centered" ? "mx-auto w-full max-w-[760px] px-4" : "w-full px-4", endPadding > 0 ? "pt-4" : "py-4", innerClassName)}
        >
          <div className="relative w-full" style={{ height: `${virtualizer.getTotalSize()}px` }}>
            {virtualItems.map((virtualRow) => {
              const item = items[virtualRow.index];
              if (item === undefined) return null;
              return (
                <div
                  key={virtualRow.key}
                  data-index={virtualRow.index}
                  ref={virtualizer.measureElement}
                  className={cn("absolute top-0 left-0 w-full min-w-0", virtualRow.index < items.length - 1 && gapClassName)}
                  style={{ transform: `translateY(${virtualRow.start}px)` }}
                >
                  {renderItem(item, virtualRow.index)}
                </div>
              );
            })}
          </div>
        </div>
      </section>

      {showLatest ? (
        <div
          data-part="virtual-list-latest"
          className="pointer-events-none absolute inset-x-0 bottom-[calc(var(--slot-footer-h,0px)+var(--space-sm))] z-sticky flex justify-center"
        >
          {jumpLabel ? (
            <Button
              size="xs"
              variant="secondary"
              data-part="virtual-list-jump"
              onClick={scrollToBottom}
              icon={<ArrowDown className="size-[var(--icon-xs)]" strokeWidth={1.75} aria-hidden />}
              className="pointer-events-auto rounded-full border-border-subtle bg-surface-raised shadow-float"
            >
              {jumpLabel}
            </Button>
          ) : (
            <button
              type="button"
              onClick={scrollToBottom}
              aria-label={latestLabel ? `Scroll to ${latestLabel}` : "Scroll to Latest"}
              title={latestLabel ? `Scroll to ${latestLabel}` : "Scroll to Latest"}
              className="kit-focus-ring kit-pressable pointer-events-auto relative inline-flex size-8 cursor-pointer items-center justify-center rounded-full border border-border-subtle bg-surface-raised/90 text-icon shadow-float backdrop-blur-md transition-colors hover:bg-surface-raised hover:text-fg"
            >
              <ArrowDown className="size-[var(--icon-sm)]" strokeWidth={1.75} aria-hidden />
              {latestBusy ? (
                <span
                  data-part="virtual-list-latest-busy"
                  role="img"
                  aria-label="running"
                  className="absolute -top-0.5 -right-0.5 inline-block size-2.5 shrink-0 animate-pulse rounded-full border-2 border-surface-raised bg-action motion-reduce:animate-none"
                />
              ) : null}
            </button>
          )}
        </div>
      ) : null}
    </div>
  );
}
