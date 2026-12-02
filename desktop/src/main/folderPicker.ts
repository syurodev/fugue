// The folder picker IPC handler (FUG-148). It opens the operating system's
// directory chooser over the window that asked and returns the one path the
// user picked. The renderer sends no arguments, so every option of the dialog
// is fixed here, and a request from anything but the trusted app frame gets
// the same answer as a cancel.
import type { IpcInvokeEventLike } from "./windowManager";

export interface FolderPickerDeps {
  /** The window of a trusted sender, or null for any other sender. */
  trustedWindow(event: IpcInvokeEventLike): { readonly id: number } | null;
  /** Opens the directory chooser over the window; resolves with the chosen paths, empty on cancel. */
  chooseDirectory(windowId: number): Promise<readonly string[]>;
}

export function createFolderPickerHandler(deps: FolderPickerDeps): (event: IpcInvokeEventLike) => Promise<string | null> {
  return async (event) => {
    const win = deps.trustedWindow(event);
    if (!win) return null;
    const paths = await deps.chooseDirectory(win.id);
    const first = paths[0];
    return typeof first === "string" && first !== "" ? first : null;
  };
}
