import { useVirtualizer } from "@tanstack/react-virtual";
import { ArrowDown } from "lucide-react";
import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { Button } from "./Button";
import { cn } from "./cn";

export const DEFAULT_VIRTUAL_OVERSCAN = 6;
export const DEFAULT_ESTIMATE_SIZE = 72;
export const BOTTOM_FOLLOW_THRESHOLD_PX = 24;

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

export interface VirtualListProps<T> {
  items: readonly T[];
  renderItem: (item: T, index: number) => ReactNode;
  getItemKey?: (item: T, index: number) => string | number;
  estimateSize?: (index: number) => number;
  overscan?: number;
  layout?: VirtualListLayout;
  followBottom?: boolean;
  latestLabel?: string;
  gapClassName?: string;
  className?: string;
  viewportClassName?: string;
  ariaLabel?: string;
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
  gapClassName = "pb-3",
  className,
  viewportClassName,
  ariaLabel,
}: VirtualListProps<T>) {
  const scrollRef = useRef<HTMLElement | null>(null);
  const lastScrollTopRef = useRef(0);
  const [isPinned, setIsPinned] = useState(true);

  const virtualizer = useVirtualizer({
    count: items.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: estimateSize ?? (() => DEFAULT_ESTIMATE_SIZE),
    overscan,
    getItemKey: getItemKey
      ? (index) => {
          const item = items[index];
          return item !== undefined ? getItemKey(item, index) : index;
        }
      : undefined,
    measureElement: (el) => el.getBoundingClientRect().height,
  });

  const scrollToBottom = useCallback(() => {
    setIsPinned(true);
    if (items.length === 0) return;
    virtualizer.scrollToIndex(items.length - 1, { align: "end" });
  }, [items.length, virtualizer]);

  useEffect(() => {
    if (!followBottom || !isPinned || items.length === 0) return;
    virtualizer.scrollToIndex(items.length - 1, { align: "end" });
  }, [followBottom, isPinned, items.length, virtualizer]);

  const handleScroll = useCallback(() => {
    const el = scrollRef.current;
    if (!el || !followBottom) return;
    const { scrollTop, clientHeight, scrollHeight } = el;
    const next = nextFollowBottomState(isPinned, scrollTop, lastScrollTopRef.current, clientHeight, scrollHeight);
    lastScrollTopRef.current = scrollTop;
    if (next !== isPinned) {
      setIsPinned(next);
    }
  }, [followBottom, isPinned]);

  const virtualItems = virtualizer.getVirtualItems();
  const showLatest = shouldShowLatestButton(followBottom, isPinned, items.length);

  return (
    <div data-part="virtual-list" className={cn("relative flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden", className)}>
      <section
        ref={scrollRef}
        aria-label={ariaLabel}
        data-part="virtual-list-viewport"
        onScroll={handleScroll}
        className={cn("kit-focus-ring min-h-0 min-w-0 flex-1 overflow-y-auto overscroll-contain", viewportClassName)}
      >
        <div data-part="virtual-list-inner" className={cn(layout === "centered" ? "mx-auto w-full max-w-[760px] px-4 py-4" : "w-full p-4")}>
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
        <div data-part="virtual-list-latest" className="pointer-events-none absolute right-4 bottom-4 z-sticky flex justify-end">
          <Button
            size="sm"
            variant="secondary"
            onClick={scrollToBottom}
            className="pointer-events-auto border border-border-subtle bg-surface-raised shadow-float"
            icon={<ArrowDown className="size-[var(--icon-sm)]" strokeWidth={1.5} aria-hidden />}
          >
            {latestLabel}
          </Button>
        </div>
      ) : null}
    </div>
  );
}
