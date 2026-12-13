// The private key file chooser is the second OS dialog a renderer may open (FUG-287). Like the folder
// picker it offers one file and answers with a path and nothing else; the renderer never reads the file, and the host
// reads it as a key file when it connects (SSH-11). The renderer may name where the dialog starts, but only by a kind
// from a fixed set: main turns the kind into a folder, and a path from the renderer is never accepted (FUG-291).

export const KEY_FILE_PICKER_CHANNEL = "fugue:pick-key-file";

/** Where the dialog starts: `ssh` is ~/.ssh (SSH key files), `home` is the home directory (database CA, certificate and key files). */
export type KeyFileStart = "ssh" | "home";

export const KEY_FILE_STARTS: readonly KeyFileStart[] = ["ssh", "home"];

/** The kind main acts on: anything that is not one of the fixed kinds is the SSH default. */
export const keyFileStartOf = (value: unknown): KeyFileStart => (value === "home" ? "home" : "ssh");

export interface KeyFilePickerBridge {
  /** The absolute path the user chose, or null when they cancelled, the window is not trusted or the path is out of bounds. */
  pickKeyFile(start?: KeyFileStart): Promise<string | null>;
}
