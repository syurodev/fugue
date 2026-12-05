// The rows of the source folders list (DA-E19, DA-E20, §5.3.1) and the rules
// that act on them. Pure: no React, no host. A picked path is untrusted
// data; the checks here are only those the dialog needs to guide the user —
// a path not already in the list and a name in the form the host accepts —
// and the host still enforces every root rule when the row is posted.

import type { RootAccess, RootDetailVM } from "../../data";

export type RemovalState = "none" | "confirming" | "removed";

export interface FolderRow {
  /** Stable for the life of the dialog; never shown. */
  readonly key: string;
  /** `existing` rows are roots the host already has; their path is read-only. */
  readonly origin: "new" | "existing";
  readonly name: string;
  /** The root's name as the host has it; empty for a new row. */
  readonly savedName: string;
  readonly path: string;
  readonly access: RootAccess;
  readonly savedAccess: RootAccess;
  readonly removal: RemovalState;
  /** Line 3 of the row: the host's message for the step that failed on it. */
  readonly error: string | null;
}

export const ACCESS_LABELS: Readonly<Record<RootAccess, string>> = { rw: "Read & write", ro: "Read only" };

/** The name form the host enforces (`ValidateRootName` in `internal/workspace`). */
export const ROOT_NAME_PATTERN = /^[a-z0-9][a-z0-9-]{0,31}$/;
export const MAX_ROOT_NAME_LENGTH = 32;

export function rowsFromRoots(roots: readonly RootDetailVM[]): readonly FolderRow[] {
  return roots.map((root, i) => ({
    key: `root-${i}-${root.name}`,
    origin: "existing",
    name: root.name,
    savedName: root.name,
    path: root.path,
    access: root.access,
    savedAccess: root.access,
    removal: "none",
    error: null,
  }));
}

/**
 * The folder's own name, slugified into a root name the host accepts: the last
 * path segment, whichever separator the path uses, lowercased with every run of
 * characters outside the rule collapsed into one hyphen. A segment with nothing
 * left after that (`/`, `:` or `___`) falls back to `root`.
 */
export function defaultRootName(path: string): string {
  const segments = path.split(/[\\/]+/).filter((s) => s !== "");
  const last = segments[segments.length - 1];
  if (!last || last === ":") return "root";
  const slug = last
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, MAX_ROOT_NAME_LENGTH)
    .replace(/-+$/, "");
  return slug === "" ? "root" : slug;
}

/** `api`, then `api-2`, `api-3`, … the first name no live row holds, suffix and all kept within the host's length rule. */
export function uniqueRootName(base: string, taken: ReadonlySet<string>): string {
  if (!taken.has(base)) return base;
  for (let n = 2; ; n += 1) {
    const suffix = `-${n}`;
    const candidate = base.slice(0, MAX_ROOT_NAME_LENGTH - suffix.length).replace(/-+$/, "") + suffix;
    if (!taken.has(candidate)) return candidate;
  }
}

/** A row that still counts: a removed row has freed its path and name. */
const live = (row: FolderRow): boolean => row.removal !== "removed";

function samePath(a: string, b: string): boolean {
  const trim = (p: string) => (p.length > 1 ? p.replace(/[\\/]+$/, "") : p);
  return trim(a) === trim(b);
}

export type AddResult =
  | { readonly ok: true; readonly rows: readonly FolderRow[]; readonly row: FolderRow }
  /** `duplicateOf` is the row that already holds the path, so the error can show on that row. */
  | { readonly ok: false; readonly error: string; readonly duplicateOf?: string };

/** A key no row holds: one past the highest `new-<n>` in the list. */
function nextKey(rows: readonly FolderRow[]): string {
  let highest = 0;
  for (const row of rows) {
    const n = row.key.startsWith("new-") ? Number(row.key.slice(4)) : 0;
    if (Number.isInteger(n) && n > highest) highest = n;
  }
  return `new-${highest + 1}`;
}

/** Adds a row for `path`, or refuses a path the list already holds. */
export function addFolder(rows: readonly FolderRow[], rawPath: string): AddResult {
  const path = rawPath.trim();
  if (path === "") return { ok: false, error: "Enter a folder path" };
  const duplicate = rows.find((row) => live(row) && samePath(row.path, path));
  if (duplicate) return { ok: false, error: "This folder is already in the list", duplicateOf: duplicate.key };
  const taken = new Set(rows.filter(live).map((row) => row.name));
  const row: FolderRow = {
    key: nextKey(rows),
    origin: "new",
    name: uniqueRootName(defaultRootName(path), taken),
    savedName: "",
    path,
    access: "rw",
    savedAccess: "rw",
    removal: "none",
    error: null,
  };
  return { ok: true, rows: [...rows, row], row };
}

export function patchRow(rows: readonly FolderRow[], key: string, patch: Partial<FolderRow>): readonly FolderRow[] {
  return rows.map((row) => (row.key === key ? { ...row, ...patch } : row));
}

/** ✕ on a row: a new row goes at once, an existing one asks first. */
export function requestRemove(rows: readonly FolderRow[], key: string): readonly FolderRow[] {
  const row = rows.find((r) => r.key === key);
  if (!row) return rows;
  if (row.origin === "new") return rows.filter((r) => r.key !== key);
  return patchRow(rows, key, { removal: "confirming", error: null });
}

export const confirmRemove = (rows: readonly FolderRow[], key: string): readonly FolderRow[] => patchRow(rows, key, { removal: "removed", error: null });
export const keepRow = (rows: readonly FolderRow[], key: string): readonly FolderRow[] => patchRow(rows, key, { removal: "none" });

/** Undo puts a removed row back unless its name or path was taken since. */
export function undoRemove(rows: readonly FolderRow[], key: string): readonly FolderRow[] {
  const row = rows.find((r) => r.key === key);
  if (!row) return rows;
  const clash = rows.some((other) => other.key !== key && live(other) && (other.name === row.name || samePath(other.path, row.path)));
  if (!clash) return patchRow(rows, key, { removal: "none" });
  return patchRow(rows, key, { removal: "none", name: uniqueRootName(row.name, new Set(rows.filter((r) => r.key !== key && live(r)).map((r) => r.name))) });
}

export interface RowProblem {
  readonly key: string;
  readonly message: string;
}

/** What blocks a submit: a blank, a repeated or a misformed name. Shown only after the first submit attempt. */
export function rowProblems(rows: readonly FolderRow[]): readonly RowProblem[] {
  const problems: RowProblem[] = [];
  const seen = new Set<string>();
  for (const row of rows.filter(live)) {
    const name = row.name.trim();
    if (name === "") problems.push({ key: row.key, message: "Enter a name for this folder" });
    else if (seen.has(name)) problems.push({ key: row.key, message: "Another folder in this workspace has this name" });
    else if (!ROOT_NAME_PATTERN.test(name)) problems.push({ key: row.key, message: "Use lowercase letters, numbers, and hyphens (max 32 characters)" });
    seen.add(name);
  }
  return problems;
}

export function rowEdited(row: FolderRow): boolean {
  return row.origin === "existing" && row.removal === "none" && (row.name.trim() !== row.savedName || row.access !== row.savedAccess);
}

/** Whether the list differs from what the host has: a rename, a removal, an edit or a new row. */
export function rowsDirty(rows: readonly FolderRow[]): boolean {
  return rows.some((row) => row.origin === "new" || row.removal === "removed" || rowEdited(row));
}
