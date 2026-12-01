// Private host log allocation & filtered host environment (DA-07, ES-05).
// Mirrors pkg/client/hostlog_unix.go and ui/internal/hostconn/start.go:
// dataDir and dataDir/logs must be private (0700), log files are 0600 with
// O_NOFOLLOW, up to 5 logs are retained, and secrets never enter the child env.

import fs from "node:fs";
import path from "node:path";
import { ENV_DATA_DIR, UntrustedHostError } from "../hostlink/socket";

const MAX_HOST_LOGS = 5;
const MAX_HOST_LOG_ATTEMPTS = 1024;
const S_IFMT = 0o170000;
const S_IFDIR = 0o040000;
const S_IFREG = 0o100000;
const S_IFLNK = 0o120000;

const ALLOWED_HOST_ENV_KEYS: readonly string[] = ["HOME", "PATH", "XDG_RUNTIME_DIR", "XDG_CONFIG_HOME", "TMPDIR", "LANG", "SYNX_FUGUE_LOG_LEVEL"];

/** Builds the filtered environment passed to `fugue serve`. */
export function hostEnvironment(env: Readonly<Record<string, string | undefined>>, dataDir: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const key of ALLOWED_HOST_ENV_KEYS) {
    const val = env[key];
    if (val !== undefined) out[key] = val;
  }
  out[ENV_DATA_DIR] = dataDir;
  return out;
}

function errorCode(err: unknown): string | undefined {
  return (err as NodeJS.ErrnoException | null)?.code;
}

function checkPrivateMode(stat: fs.Stats, uid: number, isDir: boolean, targetPath: string): void {
  const kind = stat.mode & S_IFMT;
  const expectedKind = isDir ? S_IFDIR : S_IFREG;
  const expectedPerm = isDir ? 0o700 : 0o600;
  if (kind !== expectedKind || stat.uid !== uid || (stat.mode & 0o777) !== expectedPerm) {
    throw new UntrustedHostError(
      isDir ? "not_private_directory" : "not_private_file",
      `${targetPath} must be owned by current user with mode ${expectedPerm.toString(8)}`,
    );
  }
}

/** Ensures `dir` exists as a private real directory owned by `uid` with mode 0700. */
export async function ensurePrivateDir(dir: string, uid: number = typeof process.getuid === "function" ? process.getuid() : -1): Promise<void> {
  if (process.platform !== "linux" && process.platform !== "darwin") {
    throw new UntrustedHostError("unsupported_platform", process.platform);
  }
  await fs.promises.mkdir(dir, { recursive: true, mode: 0o700 });
  const c = fs.constants;
  let handle: fs.promises.FileHandle;
  try {
    handle = await fs.promises.open(dir, c.O_RDONLY | c.O_NOFOLLOW | c.O_DIRECTORY);
  } catch (err) {
    const code = errorCode(err);
    if (code === "ELOOP" || code === "ENOTDIR") {
      const linked = await fs.promises.lstat(dir).then(
        (s) => (s.mode & S_IFMT) === S_IFLNK,
        () => false,
      );
      throw new UntrustedHostError(linked ? "symlink" : "not_private_directory", `${dir} is unsafe (${code})`);
    }
    throw err;
  }
  try {
    const stat = await handle.stat();
    checkPrivateMode(stat, uid, true, dir);
  } finally {
    await handle.close();
  }
}

function parseLogNumber(name: string): number | null {
  const match = /^host-(\d+)\.log$/.exec(name);
  if (!match) return null;
  const num = Number(match[1]);
  return Number.isSafeInteger(num) ? num : null;
}

async function listHostLogs(logsDir: string): Promise<{ name: string; num: number }[]> {
  const entries = await fs.promises.readdir(logsDir, { withFileTypes: true });
  const logs: { name: string; num: number }[] = [];
  for (const entry of entries) {
    const num = parseLogNumber(entry.name);
    if (num === null) continue;
    try {
      const st = await fs.promises.lstat(path.join(logsDir, entry.name));
      if ((st.mode & S_IFMT) !== S_IFREG) continue;
      logs.push({ name: entry.name, num });
    } catch {
      // ignore vanished entry
    }
  }
  logs.sort((a, b) => (a.num === b.num ? b.name.localeCompare(a.name) : b.num - a.num));
  return logs;
}

async function pruneOldLogs(logsDir: string): Promise<void> {
  const logs = await listHostLogs(logsDir);
  for (const old of logs.slice(MAX_HOST_LOGS)) {
    try {
      await fs.promises.unlink(path.join(logsDir, old.name));
    } catch {
      // best effort cleanup
    }
  }
}

export interface HostLogHandle {
  readonly fd: number;
  readonly logPath: string;
  close(): Promise<void>;
}

/** Creates a 0600 host log file inside `<dataDir>/logs` (0700) and prunes old logs. */
export async function openHostLog(dataDir: string, uid: number = typeof process.getuid === "function" ? process.getuid() : -1): Promise<HostLogHandle> {
  await ensurePrivateDir(dataDir, uid);
  const logsDir = path.join(dataDir, "logs");
  await ensurePrivateDir(logsDir, uid);

  const existing = await listHostLogs(logsDir);
  let next = existing.length > 0 ? (existing[0]?.num ?? 0) : 0;
  const flags = fs.constants.O_CREAT | fs.constants.O_EXCL | fs.constants.O_WRONLY | fs.constants.O_NOFOLLOW;

  for (let attempt = 0; attempt < MAX_HOST_LOG_ATTEMPTS; attempt++) {
    next += 1;
    const logPath = path.join(logsDir, `host-${next}.log`);
    let handle: fs.promises.FileHandle;
    try {
      handle = await fs.promises.open(logPath, flags, 0o600);
    } catch (err) {
      if (errorCode(err) === "EEXIST") continue;
      throw err;
    }
    try {
      const stat = await handle.stat();
      checkPrivateMode(stat, uid, false, logPath);
    } catch (err) {
      await handle.close();
      throw err;
    }
    await pruneOldLogs(logsDir);
    return {
      fd: handle.fd,
      logPath,
      close: () => handle.close(),
    };
  }
  throw new Error("host log sequence or retry limit exhausted");
}
