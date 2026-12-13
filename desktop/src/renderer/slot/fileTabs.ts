// The tabs of a File slot (FUG-261): one slot holds several files; opening a file that is already open focuses
// its tab instead of adding another. Pure, so the table is testable without a DOM.

import type { FileTab } from "./types";

/** The most tabs a File slot keeps; opening one more drops the oldest tab that is not the one being opened. */
export const MAX_FILE_TABS = 20;

/**
 * The tabs after opening `incoming` in a slot that holds `current`. A file already open keeps its place and takes
 * the new line; a diff it did not get this time stays (an edit's diff is not lost by opening the file from a read).
 * The last incoming path is the active one.
 */
export function mergeFileTabs(
  current: readonly FileTab[],
  incoming: readonly FileTab[],
  /** A path whose tab holds unsaved changes: it is never the one dropped to make room. */
  keep: (path: string) => boolean = () => false,
): { readonly files: readonly FileTab[]; readonly active: string | undefined } {
  let files = [...current];
  for (const tab of incoming) {
    const at = files.findIndex((f) => f.path === tab.path);
    if (at < 0) {
      files.push(tab);
      continue;
    }
    const old = files[at];
    files[at] = { ...tab, diff: tab.diff ?? old?.diff, caret: tab.caret ?? old?.caret, scrollTop: tab.scrollTop ?? old?.scrollTop, sql: tab.sql ?? old?.sql };
  }
  const active = incoming.at(-1)?.path ?? files.at(-1)?.path;
  while (files.length > MAX_FILE_TABS) {
    const drop = files.findIndex((f) => f.path !== active && !keep(f.path));
    if (drop < 0) break;
    files = files.filter((_, i) => i !== drop);
  }
  return { files, active };
}

/** The tabs after closing one, and the tab to show: the neighbour on the left, else on the right, else none. */
export function closeFileTab(
  files: readonly FileTab[],
  active: string | undefined,
  path: string,
): { readonly files: readonly FileTab[]; readonly active: string | undefined } {
  const at = files.findIndex((f) => f.path === path);
  if (at < 0) return { files, active };
  const rest = files.filter((f) => f.path !== path);
  if (active !== path) return { files: rest, active };
  return { files: rest, active: (rest[at - 1] ?? rest[at])?.path };
}
