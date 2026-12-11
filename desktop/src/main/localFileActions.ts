// Open with the default app and reveal in the file manager (FUG-261). The path comes from the renderer, so it is
// untrusted data: it must be an absolute path to an existing, readable regular file or directory, it is resolved
// through symlinks before anything acts on it, and a sender that is not the trusted app frame gets a refusal.
// Opening hands a file to the operating system, which may run it, so only known document, media and text types open;
// everything else is revealed in the file manager instead. Neither the path nor an error text is logged or returned.
import path from "node:path";
import type { LocalFileActionResult } from "../shared/localFiles";
import type { IpcInvokeEventLike } from "./windowManager";

/** The most a path may be; longer is refused before the disk is touched. */
export const LOCAL_FILE_PATH_MAX_CHARS = 4096;

/**
 * Extensions opened with the default app: documents, images, media and data or plain text files whose default
 * handler is a viewer or an editor. It is an allowlist because a denylist of runnable types can never be complete,
 * and the path may name a file an agent just created. Anything else, an extensionless file included, is revealed.
 * Web pages and formats a browser renders with script or stylesheets (.html, .htm, .svg, .xml) are revealed, not opened.
 */
const OPENABLE_EXTENSIONS: ReadonlySet<string> = new Set([
  ".pdf",
  ".png",
  ".jpg",
  ".jpeg",
  ".gif",
  ".webp",
  ".svg",
  ".bmp",
  ".ico",
  ".txt",
  ".md",
  ".csv",
  ".tsv",
  ".log",
  ".json",
  ".yaml",
  ".yml",
  ".toml",
  ".xml",
  ".docx",
  ".xlsx",
  ".pptx",
  ".odt",
  ".ods",
  ".odp",
  ".mp3",
  ".mp4",
  ".mov",
  ".wav",
  ".go",
  ".ts",
  ".tsx",
  ".rs",
  ".java",
  ".kt",
  ".c",
  ".h",
  ".cpp",
  ".hpp",
  ".css",
  ".sql",
  ".proto",
]);

const EXECUTE_BITS = 0o111;

export interface LocalFileStat {
  isFile(): boolean;
  isDirectory(): boolean;
  readonly mode: number;
}

export interface LocalFileActionDeps {
  trustedWindow(event: IpcInvokeEventLike): { readonly id: number } | null;
  /** Resolves symlinks; rejects when the path does not exist. */
  realpath(target: string): Promise<string>;
  stat(target: string): Promise<LocalFileStat>;
  /** Resolves when the current user can read the path. */
  canRead(target: string): Promise<void>;
  /** shell.openPath: resolves with an empty string on success. */
  openPath(target: string): Promise<string>;
  /** shell.showItemInFolder. */
  showItemInFolder(target: string): void;
  readonly platform: NodeJS.Platform;
}

/**
 * True when handing this path to the operating system could run it: anything not on the allowlist (a folder named
 * like an app bundle included), and any file with an execute bit, whatever its name.
 */
export function isRunnable(target: string, stat: LocalFileStat, platform: NodeJS.Platform): boolean {
  if (stat.isDirectory()) return /\.(app|bundle|workflow|action)$/i.test(target);
  if (!OPENABLE_EXTENSIONS.has(path.extname(target).toLowerCase())) return true;
  return platform !== "win32" && (stat.mode & EXECUTE_BITS) !== 0;
}

async function validated(deps: LocalFileActionDeps, raw: unknown): Promise<{ target: string; stat: LocalFileStat } | null> {
  if (typeof raw !== "string" || raw === "" || raw.length > LOCAL_FILE_PATH_MAX_CHARS || raw.includes("\0")) return null;
  const isAbsolute = deps.platform === "win32" ? path.win32.isAbsolute(raw) : path.posix.isAbsolute(raw);
  if (!isAbsolute) return null;
  try {
    const target = await deps.realpath(raw);
    const stat = await deps.stat(target);
    if (!stat.isFile() && !stat.isDirectory()) return null;
    await deps.canRead(target);
    return { target, stat };
  } catch {
    return null;
  }
}

export interface LocalFileActionHandlers {
  open(event: IpcInvokeEventLike, target: unknown): Promise<LocalFileActionResult>;
  reveal(event: IpcInvokeEventLike, target: unknown): Promise<LocalFileActionResult>;
}

export function createLocalFileActionHandlers(deps: LocalFileActionDeps): LocalFileActionHandlers {
  const reveal = async (event: IpcInvokeEventLike, raw: unknown): Promise<LocalFileActionResult> => {
    if (!deps.trustedWindow(event)) return "refused";
    const ok = await validated(deps, raw);
    if (!ok) return "refused";
    deps.showItemInFolder(ok.target);
    return "revealed";
  };
  return {
    reveal,
    async open(event, raw) {
      if (!deps.trustedWindow(event)) return "refused";
      const ok = await validated(deps, raw);
      if (!ok) return "refused";
      if (isRunnable(ok.target, ok.stat, deps.platform)) {
        deps.showItemInFolder(ok.target);
        return "revealed";
      }
      // shell.openPath answers a non-empty string when the system could not open it.
      return (await deps.openPath(ok.target)) === "" ? "opened" : "refused";
    },
  };
}
