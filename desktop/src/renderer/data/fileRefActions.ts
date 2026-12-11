// Which actions a file reference offers (FUG-261): the same list drives the context menu, the hover card's buttons
// and the File slot's toolbar. Pure, so the table is testable without a DOM.

import type { LocalFileVM } from "./localFile";

export type FileAction = "open-in-slot" | "open-default" | "reveal" | "copy-path" | "copy-relative-path";

export interface FileActionContext {
  /** What the host said about the path; undefined while it is still being read. */
  readonly file: LocalFileVM | undefined;
  /** The page has the preload bridge that opens and reveals. */
  readonly shell: boolean;
  /** The reference can open in the File slot: it can in a session, not in a standalone markdown view. */
  readonly canOpenInSlot: boolean;
}

/**
 * The actions in menu order. Nothing is offered for a path that is not a file or folder the host could read;
 * the File slot shows files only, so a folder has no "open in slot"; copy relative path needs a workspace root.
 */
export function fileActions({ file, shell, canOpenInSlot }: FileActionContext): readonly FileAction[] {
  if (!file) return [];
  const out: FileAction[] = [];
  if (canOpenInSlot && file.kind !== "directory") out.push("open-in-slot");
  if (shell) out.push("open-default", "reveal");
  out.push("copy-path");
  if (file.rootRelativePath !== "") out.push("copy-relative-path");
  return out;
}

export const FILE_ACTION_LABELS: Readonly<Record<FileAction, string>> = {
  "open-in-slot": "Open in File slot",
  "open-default": "Open with default app",
  reveal: "Reveal in file manager",
  "copy-path": "Copy path",
  "copy-relative-path": "Copy relative path",
};

/** The path a copy action puts on the clipboard. */
export function copiedPath(action: "copy-path" | "copy-relative-path", file: LocalFileVM): string {
  return action === "copy-relative-path" ? file.rootRelativePath : file.resolvedPath;
}
