// What a file reference needs from the slot it is drawn in (FUG-261): the session's workspace and root, and how
// to open the File slot. The session slot provides it; markdown and tool rows only read it, so a markdown view
// shown on its own (a memory entry) has no value and draws a plain badge.

import { createContext, useContext } from "react";
import type { FileRefTarget } from "./fileRefs";

export interface FileRefsValue {
  readonly workspaceId: string;
  readonly rootName: string;
  /** Opens (or focuses) the file in the File slot beside the session. */
  readonly open: (target: FileRefTarget) => void;
}

export const FileRefsContext = createContext<FileRefsValue | null>(null);

/** The file reference scope, or null outside a session (then references are not interactive). */
export function useFileRefs(): FileRefsValue | null {
  return useContext(FileRefsContext);
}
