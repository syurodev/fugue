// The handlers of a file reference's actions (FUG-261), shared by the hover card, the context menu and the File
// slot's toolbar. Open and reveal send the canonical path the host returned to the main process, which checks it
// again; nothing here takes a path from the page's text.

import { useCallback, useMemo, useState } from "react";
import { actionNote, copiedPath, copyText, type FileAction, type FileRefTarget, fileActions, type LocalFileVM, localFileShell, useFileRefs } from "../data";

export interface FileActionsApi {
  readonly actions: readonly FileAction[];
  /** A short line about the last action when it did not simply work; empty otherwise. */
  readonly note: string;
  run(action: FileAction): void;
}

/** The actions available for one reference and a way to run them; `file` is what the host said about it. */
export function useFileActions(file: LocalFileVM | undefined, target: FileRefTarget): FileActionsApi {
  const refs = useFileRefs();
  const shell = useMemo(() => localFileShell(), []);
  const path = target.path;
  // The note belongs to the reference it was made for: a viewer that moves to another path shows none.
  const [noted, setNoted] = useState<{ readonly path: string; readonly note: string }>({ path, note: "" });
  const note = noted.path === path ? noted.note : "";
  const open = refs?.open;
  const line = target.line;
  const lineEnd = target.lineEnd;
  const diff = target.diff;

  const run = useCallback(
    (action: FileAction) => {
      if (!file) return;
      const setNote = (text: string) => setNoted({ path, note: text });
      setNote("");
      if (action === "open-in-slot") open?.({ path, line, lineEnd, diff });
      else if (action === "open-default") void shell?.open(file.resolvedPath).then((r) => setNote(actionNote(r, "open")));
      else if (action === "reveal") void shell?.reveal(file.resolvedPath).then((r) => setNote(actionNote(r, "reveal")));
      else void copyText(copiedPath(action, file)).then((ok) => setNote(ok ? "" : "Could not copy"));
    },
    [file, open, shell, path, line, lineEnd, diff],
  );

  return { actions: fileActions({ file, shell: shell !== undefined, canOpenInSlot: open !== undefined }), note, run };
}
