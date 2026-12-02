// The folder picker is the one OS dialog a renderer may open. The channel and
// the bridge shape live here so the preload and the main process agree; the
// renderer can pass nothing to it, so it cannot widen what the dialog does.

export const FOLDER_PICKER_CHANNEL = "fugue:pick-folder";

export interface FolderPickerBridge {
  /** The absolute path the user chose, or null when they cancelled or the window is not trusted. */
  pickFolder(): Promise<string | null>;
}
