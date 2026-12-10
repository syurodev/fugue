import { useLayoutEffect, useRef, useState } from "react";
import { cn } from "./cn";

export type ProgressTone = "default" | "info" | "success" | "warning" | "danger";
export type ResolvedProgressTone = "info" | "success" | "warning" | "danger";
export type ProgressSize = "md" | "sm";
export type ProgressSegmentKind = "used" | "secondary" | "rest";

export const PROGRESS_LINE_WIDTH_PX = 3;
export const PROGRESS_LINE_GAP_PX = 2;
const DEFAULT_SEGMENT_COUNT = 40;

const LEVEL_RANK: Record<Exclude<ProgressTone, "info">, number> = {
  default: 0,
  success: 1,
  warning: 2,
  danger: 3,
};

const TONE_CLASS: Record<ResolvedProgressTone, string> = {
  info: "bg-status-info",
  success: "bg-status-success",
  warning: "bg-status-warning",
  danger: "bg-status-danger",
};

export function clampUnit(value: number): number {
  if (!Number.isFinite(value) || value <= 0) return 0;
  if (value >= 1) return 1;
  return value;
}

/**
 * Resolves the effective progress tone from value and caller floor (ui-kit §6.5):
 * < 0.70 is success, 0.70..< 0.85 is warning, >= 0.85 is danger.
 * A caller may raise the severity level, never lower it. `info` stays `info`.
 */
export function resolveProgressTone(tone: ProgressTone, value: number): ResolvedProgressTone {
  if (tone === "info") return "info";
  const v = clampUnit(value);
  const level: Exclude<ResolvedProgressTone, "info"> = v >= 0.85 ? "danger" : v >= 0.7 ? "warning" : "success";
  return LEVEL_RANK[tone] > LEVEL_RANK[level] ? (tone as Exclude<ResolvedProgressTone, "info">) : level;
}

/** Number of rounded vertical lines fitting inside `widthPx` (ui-kit §3.9). */
export function lineRowCount(widthPx: number, lineWidth = PROGRESS_LINE_WIDTH_PX, gap = PROGRESS_LINE_GAP_PX): number {
  if (widthPx <= 0 || lineWidth <= 0 || gap < 0) return 0;
  return Math.floor((widthPx + gap) / (lineWidth + gap));
}

/**
 * Classifies each segment in a determinate one- or two-tier line row (ui-kit §6.5).
 * Secondary is active only when strictly greater than `value`.
 */
export function progressSegments(count: number, value: number, secondary = 0): ProgressSegmentKind[] {
  if (count <= 0) return [];
  const v = clampUnit(value);
  const sec = clampUnit(secondary);
  const hasSecondary = sec > v;
  const out: ProgressSegmentKind[] = new Array(count);
  for (let i = 0; i < count; i++) {
    const mid = (i + 0.5) / count;
    if (mid <= v || (v > 0 && i === 0)) {
      out[i] = "used";
    } else if (hasSecondary && (mid <= sec || (sec > 0 && i === 0))) {
      out[i] = "secondary";
    } else {
      out[i] = "rest";
    }
  }
  return out;
}

export interface ProgressProps {
  /** Determinate fraction in [0, 1]. */
  value: number;
  /** Optional second-tier fraction in [0, 1]; <= value disables tier 2. */
  secondary?: number;
  tone?: ProgressTone;
  size?: ProgressSize;
  /** Accessible label for screen readers. */
  label?: string;
  /** Override segment count (mainly for deterministic testing); otherwise measured from width. */
  segments?: number;
  className?: string;
}

/**
 * Determinate one- or two-tier segmented progress bar (ui-kit §3.9, §6.5):
 * left-anchored row of rounded vertical lines with no track and no animation.
 */
export function Progress({ value, secondary = 0, tone = "default", size = "md", label, segments, className }: ProgressProps) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const [measuredCount, setMeasuredCount] = useState<number>(segments ?? DEFAULT_SEGMENT_COUNT);

  useLayoutEffect(() => {
    if (segments !== undefined) {
      setMeasuredCount(segments);
      return;
    }
    const el = containerRef.current;
    if (!el) return;
    const update = (width: number) => {
      const next = lineRowCount(width);
      if (next > 0) setMeasuredCount(next);
    };
    update(el.clientWidth);
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver((entries) => {
      const entry = entries[entries.length - 1];
      update(entry?.contentRect?.width ?? el.clientWidth);
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, [segments]);

  const v = clampUnit(value);
  const sec = clampUnit(secondary);
  const resolvedTone = resolveProgressTone(tone, v);
  const activeCount = segments ?? measuredCount;
  const items = progressSegments(activeCount, v, sec).map((kind, pos) => ({ id: pos, kind }));
  const toneClass = TONE_CLASS[resolvedTone];
  const heightClass = size === "sm" ? "h-[10px]" : "h-[14px]";

  return (
    <div
      ref={containerRef}
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(v * 100)}
      data-part="progress"
      data-tone={resolvedTone}
      data-value={v.toFixed(4)}
      data-secondary={sec > v ? sec.toFixed(4) : "0"}
      className={cn("flex w-full min-w-0 [contain:inline-size] items-center gap-[2px] overflow-hidden select-none", heightClass, className)}
    >
      {items.map((item) => (
        <span
          key={item.id}
          data-segment={item.kind}
          aria-hidden
          className={cn(
            "w-[3px] shrink-0 rounded-full",
            heightClass,
            item.kind === "used" ? toneClass : item.kind === "secondary" ? cn(toneClass, "opacity-40") : "bg-line-rest",
          )}
        />
      ))}
    </div>
  );
}
