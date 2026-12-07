// The Memory slot's file dialogs (FUG-210). Export saves and import reads a
// Markdown file, and in both the path comes from the operating system's
// dialog over the window that asked: the renderer sends bytes and a suggested
// name only. A sender that is not the trusted app frame gets the answer of a
// cancel, so it cannot probe the disk or write anywhere.
import path from "node:path";
import { MEMORY_FILE_MAX_BYTES } from "../shared/memoryFiles";
import type { IpcInvokeEventLike } from "./windowManager";

export interface MemoryFilesDeps {
  trustedWindow(event: IpcInvokeEventLike): { readonly id: number } | null;
  /** Opens the save dialog (Markdown filter) over the window; resolves with the chosen path, null on cancel. */
  chooseSavePath(windowId: number, defaultName: string): Promise<string | null>;
  /** Opens the file dialog (Markdown filter) over the window; resolves with the chosen path, null on cancel. */
  chooseOpenPath(windowId: number): Promise<string | null>;
  writeFile(filePath: string, content: Uint8Array): Promise<void>;
  fileSize(filePath: string): Promise<number>;
  readFile(filePath: string): Promise<Uint8Array>;
}

const FALLBACK_NAME = "fugue-memory.md";

/** A bare file name ending in .md: any directory part, control character or reserved character of the suggestion is dropped. */
export function safeMarkdownName(suggested: unknown): string {
  if (typeof suggested !== "string") return FALLBACK_NAME;
  // Control characters are removed by code point, so the pattern needs no control-character class.
  const base = path
    .basename(suggested.replaceAll("\\", "/"))
    .split("")
    .filter((ch) => ch.charCodeAt(0) >= 0x20 && !'<>:"|?*'.includes(ch))
    .join("")
    .trim();
  if (base === "" || base === "." || base === "..") return FALLBACK_NAME;
  return base.toLowerCase().endsWith(".md") ? base : `${base}.md`;
}

export interface MemoryFilesHandlers {
  save(event: IpcInvokeEventLike, content: unknown, suggestedName: unknown): Promise<string | null>;
  open(event: IpcInvokeEventLike): Promise<{ readonly name: string; readonly content: Uint8Array } | null>;
}

export function createMemoryFilesHandlers(deps: MemoryFilesDeps): MemoryFilesHandlers {
  return {
    async save(event, content, suggestedName) {
      const win = deps.trustedWindow(event);
      if (!win) return null;
      if (!(content instanceof Uint8Array) || content.byteLength > MEMORY_FILE_MAX_BYTES)
        throw new Error("the export is not a byte array within the size limit");
      const target = await deps.chooseSavePath(win.id, safeMarkdownName(suggestedName));
      if (target === null || target === "") return null;
      await deps.writeFile(target, content);
      return path.basename(target);
    },
    async open(event) {
      const win = deps.trustedWindow(event);
      if (!win) return null;
      const source = await deps.chooseOpenPath(win.id);
      if (source === null || source === "") return null;
      // Checked before reading, so a huge file is never pulled into memory.
      if ((await deps.fileSize(source)) > MEMORY_FILE_MAX_BYTES) throw new Error("the file is larger than 32 MiB");
      return { name: path.basename(source), content: await deps.readFile(source) };
    },
  };
}
