// The two shell actions a file reference offers (FUG-261): open with the default app and reveal in the file
// manager. The channels and the bridge shape live here so the preload and the main process agree. The renderer
// sends one path string, the canonical path the host returned from ReadLocalFile; it can send nothing else, no
// command, no arguments, no app name. The main process validates the path again before acting.

export const LOCAL_FILE_OPEN_CHANNEL = "fugue:local-file-open";
export const LOCAL_FILE_REVEAL_CHANNEL = "fugue:local-file-reveal";

/** What the main process did: `revealed` is the answer to an open that is not safe (a program or script), shown in the file manager instead. */
export type LocalFileActionResult = "opened" | "revealed" | "refused";

export interface LocalFilesBridge {
  /** Opens the file or folder with the system default app. */
  openLocalFile(path: string): Promise<LocalFileActionResult>;
  /** Shows the file or folder in the system file manager. */
  revealLocalFile(path: string): Promise<LocalFileActionResult>;
}
