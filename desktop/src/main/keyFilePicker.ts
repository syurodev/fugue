// The key file chooser IPC handler (FUG-287). It opens the operating system's file dialog over the window that
// asked, with hidden files shown, and returns the one path the user picked. The renderer sends at most a start kind
// (`ssh` or `home`); every option is fixed here and any other value is the SSH default; a request from anything but the trusted app frame gets the same
// answer as a cancel. The answer is a path string within KEY_FILE_PATH_MAX_BYTES, never file content.
import { KEY_FILE_PATH_MAX_BYTES } from "../shared/allowlist";
import { type KeyFileStart, keyFileStartOf } from "../shared/keyFilePicker";
import type { IpcInvokeEventLike } from "./windowManager";

export interface KeyFilePickerDeps {
  /** The window of a trusted sender, or null for any other sender. */
  trustedWindow(event: IpcInvokeEventLike): { readonly id: number } | null;
  /** Opens the file chooser over the window; resolves with the chosen paths, empty on cancel. */
  chooseFile(windowId: number, start: KeyFileStart): Promise<readonly string[]>;
}

export function createKeyFilePickerHandler(deps: KeyFilePickerDeps): (event: IpcInvokeEventLike, start?: unknown) => Promise<string | null> {
  return async (event, start?: unknown) => {
    const win = deps.trustedWindow(event);
    if (!win) return null;
    const first = (await deps.chooseFile(win.id, keyFileStartOf(start)))[0];
    if (typeof first !== "string" || first === "") return null;
    return new TextEncoder().encode(first).byteLength > KEY_FILE_PATH_MAX_BYTES ? null : first;
  };
}
