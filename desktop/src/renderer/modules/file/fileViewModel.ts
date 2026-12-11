// How the File slot lays a file out (FUG-261). Pure, so the table is testable without a DOM.

/** The most lines drawn at once; a larger file is shown in windows the reader moves between. */
export const LINE_WINDOW = 2000;

export interface LineWindow {
  /** 0-based index of the first line drawn, and one past the last. */
  readonly start: number;
  readonly end: number;
}

/** The window of `total` lines that holds `target` (1-based, or none: the top) a quarter of the way down. */
export function lineWindow(total: number, target: number | undefined, size: number = LINE_WINDOW): LineWindow {
  if (total <= size) return { start: 0, end: total };
  const at = target && target > 0 ? Math.min(target, total) - 1 : 0;
  const start = Math.max(0, Math.min(at - Math.floor(size / 4), total - size));
  return { start, end: start + size };
}

/** The window one step further up or down, kept inside the file. */
export function moveWindow(window: LineWindow, total: number, direction: "earlier" | "later", size: number = LINE_WINDOW): LineWindow {
  if (direction === "earlier") {
    const start = Math.max(0, window.start - size);
    return { start, end: Math.min(total, start + size) };
  }
  const end = Math.min(total, window.end + size);
  return { start: Math.max(0, end - size), end };
}

/** The line to scroll to when the file opens: the reference's own line, clamped into the file. */
export function scrollTarget(line: number | undefined, total: number): number | undefined {
  if (!line || line < 1 || total < 1) return undefined;
  return Math.min(line, total);
}

/** True when `number` (1-based) lies in the referenced line or range. */
export function inReference(number: number, line: number | undefined, lineEnd: number | undefined): boolean {
  return line !== undefined && number >= line && number <= (lineEnd ?? line);
}
