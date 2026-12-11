// Open with the default app and reveal in the file manager (FUG-261). The path comes from the renderer, so it is
// untrusted data: it must be an absolute path to an existing, readable regular file or directory, it is resolved
// through symlinks before anything acts on it, and a sender that is not the trusted app frame gets a refusal.
// Opening hands a file to the operating system, which may run it, so a program, script or app bundle is revealed
// in the file manager instead of opened. Neither the path nor an error text is logged or returned.
import path from "node:path";
import type { LocalFileActionResult } from "../shared/localFiles";
import type { IpcInvokeEventLike } from "./windowManager";

/** The most a path may be; longer is refused before the disk is touched. */
export const LOCAL_FILE_PATH_MAX_CHARS = 4096;

/** Extensions the operating system may execute or install when opened. */
const RUNNABLE_EXTENSIONS: ReadonlySet<string> = new Set([
  ".sh",
  ".bash",
  ".zsh",
  ".fish",
  ".command",
  ".desktop",
  ".run",
  ".appimage",
  ".bin",
  ".exe",
  ".bat",
  ".cmd",
  ".com",
  ".msi",
  ".msp",
  ".scr",
  ".lnk",
  ".ps1",
  ".psm1",
  ".vbs",
  ".vbe",
  ".wsf",
  ".wsh",
  ".reg",
  ".dll",
  ".jar",
  ".app",
  ".pkg",
  ".dmg",
  ".workflow",
  ".action",
  ".scpt",
  ".terminal",
]);

/** Extensions the Windows script host runs when opened; elsewhere they are source files an editor opens. */
const WINDOWS_SCRIPT_EXTENSIONS: ReadonlySet<string> = new Set([".js", ".jse"]);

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

/** True when handing this path to the operating system could run it. */
export function isRunnable(target: string, stat: LocalFileStat, platform: NodeJS.Platform): boolean {
  const ext = path.extname(target).toLowerCase();
  if (RUNNABLE_EXTENSIONS.has(ext) || (platform === "win32" && WINDOWS_SCRIPT_EXTENSIONS.has(ext))) return true;
  // A file with an execute bit; a folder always has it and is not a program.
  return platform !== "win32" && stat.isFile() && (stat.mode & EXECUTE_BITS) !== 0;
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
