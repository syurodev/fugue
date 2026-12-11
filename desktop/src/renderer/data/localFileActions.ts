// The shell actions of a file reference (FUG-261): open with the default app, reveal in the file manager, copy.
// Open and reveal go through the preload bridge to the main process, which acts only on an existing, readable
// regular file or folder; the renderer sends the canonical path the host returned and nothing else. Without a
// bridge (a browser preview) the actions are absent.

import type { LocalFileActionResult } from "../../shared/localFiles";

export type { LocalFileActionResult };

export interface LocalFileShell {
  open(path: string): Promise<LocalFileActionResult>;
  reveal(path: string): Promise<LocalFileActionResult>;
}

/** The shell actions, or undefined when the page has no preload bridge. */
export function localFileShell(): LocalFileShell | undefined {
  const bridge = typeof window === "undefined" ? undefined : window.fugue;
  const open = bridge?.openLocalFile;
  const reveal = bridge?.revealLocalFile;
  if (!open || !reveal) return undefined;
  return { open: (path) => open(path), reveal: (path) => reveal(path) };
}

/** What the user is told after an action: nothing on success, a short line when the main process did something else. */
export function actionNote(result: LocalFileActionResult, action: "open" | "reveal"): string {
  if (result === "refused") return action === "open" ? "Could not open it" : "Could not show it";
  if (result === "revealed" && action === "open") return "Shown in the file manager: programs and scripts are not opened";
  return "";
}

export async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    return false;
  }
}
