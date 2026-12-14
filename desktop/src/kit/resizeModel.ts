/** Pure maths shared by every drag handle (FUG-320): the sidebar edge, the gutter between columns and the one between rows. */

export const SIDEBAR_WIDTH_MIN = 200;
export const SIDEBAR_WIDTH_MAX = 480;
export const SIDEBAR_WIDTH_DEFAULT = 260;

/** A keyboard step, and the larger one with Shift. */
export const RESIZE_STEP_PX = 16;
export const RESIZE_STEP_LARGE_PX = 64;

export type ResizeAxis = "horizontal" | "vertical";

/** Keeps `value` in `[min, max]`; a range that is turned around (`max < min`) collapses to `min`. */
export function clampSize(value: number, min: number, max: number): number {
  if (!Number.isFinite(value)) return min;
  return Math.min(Math.max(value, min), Math.max(min, max));
}

/** A saved or dragged sidebar width, whole pixels inside the allowed range; anything that is not a number is the default. */
export function clampSidebarWidth(value: unknown): number {
  if (typeof value !== "number" || !Number.isFinite(value)) return SIDEBAR_WIDTH_DEFAULT;
  return Math.round(clampSize(value, SIDEBAR_WIDTH_MIN, SIDEBAR_WIDTH_MAX));
}

export interface ResizeRange {
  readonly value: number;
  readonly min: number;
  readonly max: number;
}

/**
 * Where a key moves a handle, or null when the key does nothing. `axis` is the direction the handle moves along:
 * "horizontal" for a vertical bar (Left and Right), "vertical" for a horizontal bar (Up and Down). The other pair of
 * arrows also works, so a handle never ignores an arrow key. Right and Down grow the leading pane.
 */
export function resizeKeyTarget(key: string, shift: boolean, { value, min, max }: ResizeRange): number | null {
  const step = shift ? RESIZE_STEP_LARGE_PX : RESIZE_STEP_PX;
  switch (key) {
    case "ArrowRight":
    case "ArrowDown":
      return clampSize(value + step, min, max);
    case "ArrowLeft":
    case "ArrowUp":
      return clampSize(value - step, min, max);
    case "Home":
      return min;
    case "End":
      return Math.max(min, max);
    default:
      return null;
  }
}
