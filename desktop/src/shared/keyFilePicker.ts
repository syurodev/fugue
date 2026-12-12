// The private key file chooser is the second OS dialog a renderer may open (FUG-287). Like the folder
// picker it takes no arguments: the dialog starts in ~/.ssh and offers one file. The answer is a path
// and nothing else; the renderer never reads the file, and the host reads it as a key file when it connects (SSH-11).

export const KEY_FILE_PICKER_CHANNEL = "fugue:pick-key-file";

export interface KeyFilePickerBridge {
  /** The absolute path the user chose, or null when they cancelled, the window is not trusted or the path is out of bounds. */
  pickKeyFile(): Promise<string | null>;
}
