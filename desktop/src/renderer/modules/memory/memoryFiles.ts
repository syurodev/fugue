// The file dialogs of the Memory slot, reached through the preload bridge. The
// renderer hands over bytes and a suggested name and gets back a file name;
// the user picks the place in the operating system's dialog and the main
// process does the reading and writing, so the renderer never names a path.
// In a browser preview there is no bridge and the slot hides both buttons.

export interface MemoryFileDialogs {
  save(content: Uint8Array, suggestedName: string): Promise<string | null>;
  open(): Promise<{ readonly name: string; readonly content: Uint8Array } | null>;
}

export function memoryFileDialogs(): MemoryFileDialogs | undefined {
  const bridge = typeof window === "undefined" ? undefined : window.fugue;
  const save = bridge?.saveMemoryFile;
  const open = bridge?.openMemoryFile;
  if (!save || !open) return undefined;
  return { save: (content, name) => save(content, name), open: () => open() };
}

/** `memory-<workspace>.md` with anything that is not a letter, digit, dot or dash folded to a dash. */
export function exportFileName(workspaceName: string): string {
  const slug = workspaceName
    .toLowerCase()
    .replace(/[^a-z0-9.-]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return `memory-${slug || "workspace"}.md`;
}
