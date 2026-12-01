// App-background preference and single-owner background lease controller
// (DA-07, mirrors pkg/client/background_unix.go and ui/internal/hostconn/background.go).

import fs from "node:fs";
import path from "node:path";
import { UntrustedHostError } from "../hostlink/socket";
import { ensurePrivateDir } from "./hostLog";

const BACKGROUND_ENABLED_FILE = "background.enabled";
const BACKGROUND_LOCK_FILE = "background.lock";
const BACKGROUND_POLL_MS = 500;
const S_IFMT = 0o170000;
const S_IFREG = 0o100000;
const S_IFLNK = 0o120000;

export class BackgroundOwnedError extends Error {
  override readonly name = "BackgroundOwnedError";
  constructor() {
    super("background lease already owned");
  }
}

function errorCode(err: unknown): string | undefined {
  return (err as NodeJS.ErrnoException | null)?.code;
}

function assertPrivateRegularFile(stat: fs.Stats, uid: number, target: string): void {
  if ((stat.mode & S_IFMT) !== S_IFREG || stat.uid !== uid || (stat.mode & 0o777) !== 0o600) {
    throw new UntrustedHostError("not_private_file", `${target} must be a 0600 regular file owned by current user`);
  }
}

async function openNoFollowRead(target: string): Promise<fs.promises.FileHandle | null> {
  try {
    return await fs.promises.open(target, fs.constants.O_RDONLY | fs.constants.O_NOFOLLOW);
  } catch (err) {
    const code = errorCode(err);
    if (code === "ENOENT") return null;
    if (code === "ELOOP") throw new UntrustedHostError("symlink", `${target} is a symlink`);
    throw err;
  }
}

/** Reads the private `background.enabled` marker; defaults to false when absent. */
export async function isBackgroundEnabled(dataDir: string, uid: number = typeof process.getuid === "function" ? process.getuid() : -1): Promise<boolean> {
  await ensurePrivateDir(dataDir, uid);
  const marker = path.join(dataDir, BACKGROUND_ENABLED_FILE);
  const handle = await openNoFollowRead(marker);
  if (!handle) return false;
  try {
    assertPrivateRegularFile(await handle.stat(), uid, marker);
    return true;
  } finally {
    await handle.close();
  }
}

/** Atomically creates or removes the private `background.enabled` preference marker. */
export async function setBackgroundEnabled(
  dataDir: string,
  enabled: boolean,
  uid: number = typeof process.getuid === "function" ? process.getuid() : -1,
): Promise<void> {
  await ensurePrivateDir(dataDir, uid);
  const marker = path.join(dataDir, BACKGROUND_ENABLED_FILE);
  if (!enabled) {
    try {
      const st = await fs.promises.lstat(marker);
      if ((st.mode & S_IFMT) === S_IFLNK) {
        throw new UntrustedHostError("symlink", `${marker} is a symlink`);
      }
      await fs.promises.unlink(marker);
    } catch (err) {
      if (errorCode(err) !== "ENOENT") throw err;
    }
    return;
  }

  try {
    const handle = await fs.promises.open(marker, fs.constants.O_CREAT | fs.constants.O_EXCL | fs.constants.O_WRONLY | fs.constants.O_NOFOLLOW, 0o600);
    try {
      assertPrivateRegularFile(await handle.stat(), uid, marker);
    } finally {
      await handle.close();
    }
  } catch (err) {
    if (errorCode(err) === "EEXIST") {
      await isBackgroundEnabled(dataDir, uid);
      return;
    }
    throw err;
  }
}

function defaultIsPidAlive(pid: number): boolean {
  if (!Number.isSafeInteger(pid) || pid <= 0) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch (err) {
    return errorCode(err) === "EPERM";
  }
}

export interface BackgroundLockHandle {
  release(): Promise<void>;
}

/**
 * Acquires the single-owner background lock in `dataDir` (`0600` regular file,
 * recovering stale locks left by dead PIDs). Throws `BackgroundOwnedError` if
 * another live process already owns it.
 */
export async function tryAcquireBackgroundLock(
  dataDir: string,
  options: {
    uid?: number;
    pid?: number;
    isPidAlive?: (pid: number) => boolean;
  } = {},
): Promise<BackgroundLockHandle> {
  const uid = options.uid ?? (typeof process.getuid === "function" ? process.getuid() : -1);
  const pid = options.pid ?? process.pid;
  const isPidAlive = options.isPidAlive ?? defaultIsPidAlive;
  await ensurePrivateDir(dataDir, uid);
  const lockPath = path.join(dataDir, BACKGROUND_LOCK_FILE);

  for (let attempt = 0; attempt < 4; attempt++) {
    try {
      const handle = await fs.promises.open(lockPath, fs.constants.O_CREAT | fs.constants.O_EXCL | fs.constants.O_WRONLY | fs.constants.O_NOFOLLOW, 0o600);
      try {
        assertPrivateRegularFile(await handle.stat(), uid, lockPath);
        await handle.writeFile(JSON.stringify({ pid }), "utf8");
      } finally {
        await handle.close();
      }
      return {
        async release() {
          try {
            const existing = await openNoFollowRead(lockPath);
            if (!existing) return;
            let holder: number | null = null;
            try {
              assertPrivateRegularFile(await existing.stat(), uid, lockPath);
              const raw = await existing.readFile("utf8");
              const parsed = JSON.parse(raw) as { pid?: unknown };
              if (typeof parsed.pid === "number") holder = parsed.pid;
            } finally {
              await existing.close();
            }
            if (holder === pid) {
              await fs.promises.unlink(lockPath);
            }
          } catch (err) {
            if (errorCode(err) !== "ENOENT") {
              // ignore release errors on shutdown
            }
          }
        },
      };
    } catch (err) {
      if (errorCode(err) !== "EEXIST") throw err;
    }

    const existing = await openNoFollowRead(lockPath);
    if (!existing) continue;
    let holderPid: number | null = null;
    try {
      assertPrivateRegularFile(await existing.stat(), uid, lockPath);
      const raw = await existing.readFile("utf8");
      const parsed = JSON.parse(raw) as { pid?: unknown };
      if (typeof parsed.pid === "number") holderPid = parsed.pid;
    } catch (err) {
      if (err instanceof UntrustedHostError) {
        await existing.close();
        throw err;
      }
      // malformed/stale lock
    } finally {
      await existing.close();
    }

    if (holderPid !== null && holderPid !== pid && isPidAlive(holderPid)) {
      throw new BackgroundOwnedError();
    }
    try {
      await fs.promises.unlink(lockPath);
    } catch (err) {
      if (errorCode(err) !== "ENOENT") throw err;
    }
  }
  throw new BackgroundOwnedError();
}

export interface BackgroundControllerDeps {
  readonly dataDir: string;
  isBackgroundEnabled(dataDir: string): Promise<boolean>;
  acquireLock(dataDir: string): Promise<BackgroundLockHandle>;
  setBackgroundLease(enabled: boolean): void;
  onDisabledWithNoWindows?(): void;
  pollIntervalMs?: number;
}

/**
 * Watches the `app-background` preference marker and holds the single-owner
 * background lease (`ClientKind.APP_BACKGROUND`) while enabled.
 */
export class BackgroundController {
  private readonly pollIntervalMs: number;
  private timer: ReturnType<typeof setInterval> | null = null;
  private lock: BackgroundLockHandle | null = null;
  private active = false;
  private stopped = false;
  private checking = false;

  constructor(private readonly deps: BackgroundControllerDeps) {
    this.pollIntervalMs = deps.pollIntervalMs ?? BACKGROUND_POLL_MS;
  }

  isActive(): boolean {
    return this.active;
  }

  async sync(): Promise<boolean> {
    if (this.stopped || this.checking) return this.active;
    this.checking = true;
    try {
      let enabled = false;
      try {
        enabled = await this.deps.isBackgroundEnabled(this.deps.dataDir);
      } catch {
        enabled = false;
      }
      if (enabled && !this.active) {
        try {
          this.lock = await this.deps.acquireLock(this.deps.dataDir);
          this.active = true;
          this.deps.setBackgroundLease(true);
        } catch (err) {
          if (!(err instanceof BackgroundOwnedError)) {
            this.active = false;
          }
        }
      } else if (!enabled && this.active) {
        await this.deactivate();
        this.deps.onDisabledWithNoWindows?.();
      }
      return this.active;
    } finally {
      this.checking = false;
    }
  }

  async start(): Promise<boolean> {
    this.stopped = false;
    const active = await this.sync();
    if (!this.timer && !this.stopped) {
      this.timer = setInterval(() => {
        void this.sync();
      }, this.pollIntervalMs);
    }
    return active;
  }

  async stop(): Promise<void> {
    this.stopped = true;
    if (this.timer) {
      clearInterval(this.timer);
      this.timer = null;
    }
    await this.deactivate();
  }

  private async deactivate(): Promise<void> {
    const lock = this.lock;
    this.lock = null;
    if (this.active) {
      this.active = false;
      this.deps.setBackgroundLease(false);
    }
    await lock?.release();
  }
}
