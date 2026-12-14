// A macOS app opened from Finder, the Dock or `open` gets launchd's minimal
// PATH, and a Linux app started from a desktop launcher (the installed .deb)
// gets the session's PATH without what the user's shell rc adds, such as
// ~/.local/bin. Either way the host cannot find `claude`, `codex`, `agy` or
// `gh`. On darwin and linux the main process asks the user's login shell for
// its PATH once, merges it with the inherited PATH and a few well-known
// directories, and hands the result to the host. Windows keeps PATH untouched.
// The environment and the PATH value are never logged.

import { spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { stat } from "node:fs/promises";
import os from "node:os";
import path from "node:path";

export const LOGIN_SHELL_TIMEOUT_MS = 3_000;
const DARWIN_SHELL = "/bin/zsh";
// Linux has no /bin/zsh guarantee; /bin/sh always exists.
const LINUX_SHELL = "/bin/sh";
const MAX_OUTPUT_BYTES = 1024 * 1024;

export interface ShellExecOptions {
  readonly timeoutMs: number;
}

/** Runs `file args` with stdin from /dev/null; resolves with stdout, rejects on timeout, spawn failure or non-zero exit. */
export type ShellExecFn = (file: string, args: readonly string[], options: ShellExecOptions) => Promise<string>;

export interface LoginShellPathDeps {
  readonly platform: NodeJS.Platform;
  readonly env: Readonly<Record<string, string | undefined>>;
  readonly homeDir: string;
  readonly exec: ShellExecFn;
  readonly dirExists: (dir: string) => Promise<boolean>;
  readonly timeoutMs?: number;
}

/** Directories that commonly hold the vendor CLIs and `gh`, in lookup order. */
function wellKnownDirs(platform: NodeJS.Platform, homeDir: string): string[] {
  const local = path.posix.join(homeDir, ".local", "bin");
  if (platform === "linux") {
    return [local, "/usr/local/bin", "/snap/bin", path.posix.join(homeDir, ".npm-global", "bin"), "/home/linuxbrew/.linuxbrew/bin"];
  }
  return ["/opt/homebrew/bin", "/usr/local/bin", local];
}

/** The shell to ask: `$SHELL` when it is an absolute path, else /bin/sh on linux and /bin/zsh elsewhere. */
export function pickShell(env: Readonly<Record<string, string | undefined>>, platform: NodeJS.Platform = "darwin"): string {
  const shell = env.SHELL;
  if (shell !== undefined && shell !== "" && path.posix.isAbsolute(shell) && !shell.includes("\0")) return shell;
  return platform === "linux" ? LINUX_SHELL : DARWIN_SHELL;
}

/** Builds the `-c` script that prints PATH between two sentinels. */
export function buildPathScript(shell: string, open: string, close: string): string {
  if (path.posix.basename(shell) === "fish") {
    // fish keeps PATH as a list and has no ${VAR} expansion.
    return `printf '%s' ${open}(string join : $PATH)${close}`;
  }
  return `printf '%s' "${open}\${PATH}${close}"`;
}

/** Returns the text between the sentinels, or undefined when they are not both present. */
export function parseSentinelOutput(output: string, open: string, close: string): string | undefined {
  const start = output.indexOf(open);
  if (start < 0) return undefined;
  const from = start + open.length;
  const end = output.indexOf(close, from);
  if (end < 0) return undefined;
  return output.slice(from, end);
}

function isSafeDir(entry: string): boolean {
  return entry !== "" && path.posix.isAbsolute(entry) && !entry.includes("\0") && !entry.includes("\n") && !entry.includes("\r");
}

/**
 * Joins PATH lists, dropping empty, relative (including `.`), NUL- or
 * newline-bearing entries and duplicates; the first occurrence wins.
 */
export function mergePathLists(lists: readonly (readonly string[])[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const list of lists) {
    for (const entry of list) {
      if (!isSafeDir(entry) || seen.has(entry)) continue;
      seen.add(entry);
      out.push(entry);
    }
  }
  return out;
}

function splitPath(value: string | undefined): string[] {
  return value === undefined || value === "" ? [] : value.split(":");
}

async function queryLoginShellPath(deps: LoginShellPathDeps): Promise<string[] | undefined> {
  const shell = pickShell(deps.env, deps.platform);
  const token = randomBytes(12).toString("hex");
  const open = `__FUGUE_PATH_${token}_BEGIN__`;
  const close = `__FUGUE_PATH_${token}_END__`;
  try {
    const output = await deps.exec(shell, ["-l", "-i", "-c", buildPathScript(shell, open, close)], { timeoutMs: deps.timeoutMs ?? LOGIN_SHELL_TIMEOUT_MS });
    const value = parseSentinelOutput(output, open, close);
    return value === undefined ? undefined : splitPath(value);
  } catch {
    return undefined;
  }
}

/**
 * The PATH the host should run with. On darwin and linux this is the login-shell PATH,
 * then the inherited PATH, then the well-known directories that exist. Any
 * failure falls back to the inherited PATH. On other platforms PATH is returned as is.
 */
export async function resolveHostPath(deps: LoginShellPathDeps): Promise<string | undefined> {
  const inherited = deps.env.PATH;
  if (deps.platform !== "darwin" && deps.platform !== "linux") return inherited;

  const fromShell = (await queryLoginShellPath(deps)) ?? [];
  const known: string[] = [];
  for (const dir of wellKnownDirs(deps.platform, deps.homeDir)) {
    if (isSafeDir(dir) && (await deps.dirExists(dir))) known.push(dir);
  }
  const merged = mergePathLists([fromShell, splitPath(inherited), known]);
  return merged.length > 0 ? merged.join(":") : inherited;
}

/**
 * Real exec: no shell string, stdin from /dev/null, detached so a timeout kills
 * the whole process group (rc files may start children).
 */
export const execShell: ShellExecFn = (file, args, options) =>
  new Promise<string>((resolve, reject) => {
    const child = spawn(file, [...args], { shell: false, detached: true, stdio: ["ignore", "pipe", "pipe"], windowsHide: true });
    const chunks: Buffer[] = [];
    let size = 0;
    let settled = false;
    const killGroup = (): void => {
      try {
        if (child.pid !== undefined) process.kill(-child.pid, "SIGKILL");
      } catch {
        child.kill("SIGKILL");
      }
    };
    const finish = (err: Error | null): void => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      if (err) reject(err);
      else resolve(Buffer.concat(chunks).toString("utf8"));
    };
    const timer = setTimeout(() => {
      killGroup();
      finish(new Error("login shell timed out"));
    }, options.timeoutMs);
    child.stdout?.on("data", (chunk: Buffer) => {
      size += chunk.length;
      if (size > MAX_OUTPUT_BYTES) {
        killGroup();
        finish(new Error("login shell output too large"));
        return;
      }
      chunks.push(chunk);
    });
    child.stderr?.resume();
    child.once("error", (err) => finish(err));
    child.once("close", (code) => finish(code === 0 ? null : new Error(`login shell exited with ${code}`)));
  });

async function isDirectory(dir: string): Promise<boolean> {
  try {
    return (await stat(dir)).isDirectory();
  } catch {
    return false;
  }
}

/** Resolves the host PATH once and caches it, so a host restart reuses the value. Never rejects. */
export function createHostPathResolver(overrides: Partial<LoginShellPathDeps> = {}): () => Promise<string | undefined> {
  let cached: Promise<string | undefined> | null = null;
  return () => {
    cached ??= resolveHostPath({
      platform: process.platform,
      env: process.env,
      homeDir: os.homedir(),
      exec: execShell,
      dirExists: isDirectory,
      ...overrides,
    }).catch(() => process.env.PATH);
    return cached;
  };
}
