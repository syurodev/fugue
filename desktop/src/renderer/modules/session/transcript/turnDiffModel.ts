// How a turn's file diff reads as a quiet row (git-guard §3.2): the host stores only the
// allowlisted counts and the sealed file list, never the diff text, so the row names counts
// and paths and shows no diff lines. The host records one item per turn, also for a turn
// that changed nothing; such an item shows nothing. Pure, so the table is testable without a DOM.

import { displayView, type TranscriptItemVM } from "../../../data";

export function isTurnDiffItem(item: TranscriptItemVM): boolean {
  return item.kind === "turn_diff";
}

/** The turn's changed file count from the allowlisted metadata: it covers every changed file, even ones the sealed list left out. */
export function turnDiffChangedFiles(item: TranscriptItemVM): number {
  return item.metadata.filesAdded + item.metadata.filesModified + item.metadata.filesDeleted + item.metadata.filesRenamed;
}

/** True when the item carries no file edits to show. */
export function isEmptyTurnDiff(item: TranscriptItemVM): boolean {
  return turnDiffChangedFiles(item) === 0;
}

/** One line of the expanded list: the change kind and path, with the file's line counts. */
export interface TurnDiffFileLine {
  readonly header: string;
  readonly added: number;
  readonly removed: number;
}

export interface TurnDiffSummary {
  /** "Turn diff · 3 files". */
  readonly label: string;
  /** The sealed file list; shorter than the count when the host capped it or the vault is locked. */
  readonly files: readonly TurnDiffFileLine[];
  /** The end snapshot could not cover every changed file. */
  readonly partial: boolean;
  /** Another session wrote to the same working directory during the turn. */
  readonly overlapped: boolean;
}

export function summarizeTurnDiff(item: TranscriptItemVM): TurnDiffSummary {
  const count = turnDiffChangedFiles(item);
  return {
    label: `Turn diff · ${count} ${count === 1 ? "file" : "files"}`,
    files: displayView(item).files.map((f) => ({ header: f.header, added: f.added, removed: f.removed })),
    partial: item.metadata.status === "partial",
    overlapped: item.metadata.overlapped,
  };
}

export type FileChangeKind = "added" | "modified" | "deleted" | "renamed";

const CHANGE_HEADER = /^(added|modified|deleted|renamed)\s+(.+)$/;

/**
 * A sealed file line ("modified internal/a.go", "renamed old.go -> new.go") as the kind and the path it names, so
 * the row can draw the path as a file reference. A line in another shape has no path and stays text.
 */
export function parseFileChange(header: string): { readonly kind: FileChangeKind; readonly path: string } | undefined {
  const m = CHANGE_HEADER.exec(header.trim());
  const kind = m?.[1] as FileChangeKind | undefined;
  const rest = m?.[2];
  if (!kind || !rest) return undefined;
  const path = kind === "renamed" ? (rest.split(/\s+->\s+/).pop() ?? rest) : rest;
  return path.trim() === "" ? undefined : { kind, path: path.trim() };
}
