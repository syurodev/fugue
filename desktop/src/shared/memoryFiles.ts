// The two OS file dialogs the Memory slot may open (FUG-210). The channels and
// the bridge shape live here so the preload and the main process agree. The
// renderer passes bytes and a suggested name, never a path: the user picks the
// location in the native dialog, and the main process does the read or write.

export const MEMORY_SAVE_FILE_CHANNEL = "fugue:memory-save-file";
export const MEMORY_OPEN_FILE_CHANNEL = "fugue:memory-open-file";

/** The host's limit for ExportMemory responses and PreviewImport requests (workspace-memory §8). */
export const MEMORY_FILE_MAX_BYTES = 32 * 1024 * 1024;

export interface MemoryFilesBridge {
  /** Saves the bytes where the user chooses. Resolves with the saved file's name, or null when the user cancels or the window is not trusted. */
  saveMemoryFile(content: Uint8Array, suggestedName: string): Promise<string | null>;
  /** Reads the Markdown file the user chooses. Resolves with null on cancel; rejects when the file is over the limit or unreadable. */
  openMemoryFile(): Promise<{ readonly name: string; readonly content: Uint8Array } | null>;
}
