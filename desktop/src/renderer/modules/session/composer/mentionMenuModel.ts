import type { WorkspaceDirEntryVM } from "../../../data";

export interface MentionToken {
  /** Index of the `@`. */
  readonly start: number;
  /** Index just past the word (next whitespace or end of prompt). */
  readonly end: number;
  /** Text between `@` and the caret. */
  readonly query: string;
}

export interface MentionItem {
  readonly key: string;
  readonly name: string;
  readonly path: string;
  readonly isDir: boolean;
}

export interface PickedMentionEdit {
  readonly text: string;
  readonly caret: number;
}

const WHITESPACE = /\s/u;

/**
 * The `@mention` word at the caret, or undefined. Counts only when `@` starts a word (index 0 or
 * right after whitespace) and `caret > start`, rejecting any query containing `..` path traversal segments.
 */
export function mentionToken(text: string, caret: number | undefined): MentionToken | undefined {
  if (caret === undefined || !Number.isInteger(caret) || caret < 1 || caret > text.length) return undefined;
  let start = caret;
  while (start > 0 && !WHITESPACE.test(text.charAt(start - 1))) start--;
  if (text.charAt(start) !== "@" || caret === start) return undefined;
  let end = caret;
  while (end < text.length && !WHITESPACE.test(text.charAt(end))) end++;
  const query = text.slice(start + 1, caret);
  if (query.split("/").some((segment) => segment === "..")) return undefined;
  return { start, end, query };
}

/** Splits `@dir/sub/needle` into `{ dirPath: "dir/sub", needle: "needle" }`. */
export function splitMentionQuery(query: string): { readonly dirPath: string; readonly needle: string } {
  const normalized = query.replace(/^\/+/, "");
  const lastSlash = normalized.lastIndexOf("/");
  if (lastSlash === -1) {
    return { dirPath: "", needle: normalized };
  }
  return {
    dirPath: normalized.slice(0, lastSlash),
    needle: normalized.slice(lastSlash + 1),
  };
}

/** Case-insensitive fuzzy score: prefix > substring > ordered subsequence; -1 for no match. */
export function fuzzyMatchScore(name: string, needle: string): number {
  if (needle === "") return 0;
  const hay = name.toLowerCase();
  const q = needle.toLowerCase();
  if (hay === q) return 1000;
  if (hay.startsWith(q)) return 800 - (hay.length - q.length);
  const subIdx = hay.indexOf(q);
  if (subIdx !== -1) return 500 - subIdx * 2 - (hay.length - q.length);

  let qi = 0;
  let score = 200;
  let lastMatch = -1;
  for (let hi = 0; hi < hay.length && qi < q.length; hi++) {
    if (hay.charAt(hi) === q.charAt(qi)) {
      if (lastMatch === hi - 1) score += 10;
      else score -= hi - lastMatch;
      lastMatch = hi;
      qi += 1;
    }
  }
  return qi === q.length ? Math.max(1, score) : -1;
}

/** Filters and ranks directory entries for the `@` mention popup. */
export function rankMentionEntries(entries: readonly WorkspaceDirEntryVM[], dirPath: string, needle: string, limit = 50): readonly MentionItem[] {
  const scored: { item: MentionItem; score: number }[] = [];
  for (const entry of entries) {
    if (!entry.name || entry.name === "." || entry.name === ".." || entry.name.includes("/") || entry.name.includes("\\")) continue;
    const score = fuzzyMatchScore(entry.name, needle);
    if (score < 0) continue;
    const isDir = entry.kind === "dir" || entry.kind === "directory";
    const path = dirPath ? `${dirPath}/${entry.name}` : entry.name;
    scored.push({
      item: { key: `${isDir ? "d" : "f"}:${path}`, name: entry.name, path, isDir },
      score,
    });
  }

  scored.sort((a, b) => {
    if (needle !== "" && b.score !== a.score) return b.score - a.score;
    if (a.item.isDir !== b.item.isDir) return a.item.isDir ? -1 : 1;
    return a.item.name.localeCompare(b.item.name);
  });

  return scored.slice(0, limit).map((entry) => entry.item);
}

/**
 * Replaces the `@word` under the caret:
 * - picking a folder inserts `@path/` with caret right after `/` so the user can keep browsing inside it;
 * - picking a file inserts `@path ` (reusing an existing trailing space) with caret after the space.
 */
export function pickedMentionEdit(text: string, token: Pick<MentionToken, "start" | "end">, item: Pick<MentionItem, "path" | "isDir">): PickedMentionEdit {
  const before = text.slice(0, token.start);
  const after = text.slice(token.end);
  if (item.isDir) {
    const inserted = `@${item.path}/`;
    return { text: `${before}${inserted}${after}`, caret: before.length + inserted.length };
  }
  const inserted = `@${item.path}`;
  const reuse = after.startsWith(" ");
  return { text: `${before}${inserted}${reuse ? "" : " "}${after}`, caret: before.length + inserted.length + 1 };
}
