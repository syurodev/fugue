/** A path split for display: `head` may be cut by the layout, `tail` (the file name) is always shown. */
export interface ShortPath {
  readonly head: string;
  readonly tail: string;
}

/** Paths longer than this many characters are shortened from the start. */
export const PATH_MAX_CHARS = 44;

const ELLIPSIS = "…";

/** Keeps the end of a name that is longer than `max`, cutting its middle so the extension survives. */
function middleCut(name: string, max: number): string {
  if (name.length <= max) return name;
  const keep = max - 1;
  const tailLen = Math.ceil(keep / 2);
  const headLen = keep - tailLen;
  return `${name.slice(0, headLen)}${ELLIPSIS}${name.slice(name.length - tailLen)}`;
}

/**
 * Shortens a path for a chip while the last segment stays readable: short paths are returned whole, longer ones
 * keep as many trailing segments as fit after a leading ellipsis. The caller keeps the full path in `title` and
 * the accessible name, so nothing is lost.
 */
export function shortenPath(path: string, max: number = PATH_MAX_CHARS): ShortPath {
  if (path.length <= max) return { head: "", tail: path };
  const trimmed = path.endsWith("/") ? path.slice(0, -1) : path;
  const cut = trimmed.lastIndexOf("/");
  if (cut < 0) return { head: "", tail: middleCut(path, max) };
  const trailing = path.length - trimmed.length;
  const last = middleCut(trimmed.slice(cut + 1), max - 2);
  const segments = trimmed.slice(0, cut).split("/");
  let kept = "";
  for (let i = segments.length - 1; i >= 0; i--) {
    const next = `${segments[i]}/${kept}`;
    if (next.length + last.length + 1 > max) break;
    kept = next;
  }
  return { head: `${ELLIPSIS}/${kept}`, tail: last + (trailing > 0 ? "/" : "") };
}

/** The first `limit` paths and how many are folded behind the toggle. */
export function foldPaths(paths: readonly string[], limit: number, expanded: boolean): { shown: readonly string[]; hidden: number } {
  if (expanded || paths.length <= limit) return { shown: paths, hidden: 0 };
  return { shown: paths.slice(0, limit), hidden: paths.length - limit };
}
