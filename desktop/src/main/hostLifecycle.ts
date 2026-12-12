// DA-07 host autostart and bounded readiness wait in the Electron main process.
// Spawns `fugue serve --app-idle-grace` detached with shell: false, private
// 0700/0600 logs, filtered env, and waits at most 10s for an ES-05 trusted
// host socket to become ready.

import { type ChildProcess, type SpawnOptions, spawn } from "node:child_process";
import { HostNotRunningError, probeHost, UntrustedHostError } from "../hostlink/socket";
import { UnsafeExecutableError, validateExecutable } from "./hostExecutable";
import { type HostLogHandle, hostEnvironment, openHostLog } from "./hostLog";

export const STARTUP_DEADLINE_MS = 10_000;
export const EXIT_DATA_DIR_IN_USE = 8;
export const EXIT_STORE_UNSUPPORTED = 9;
const EXIT_SETTLE_POLLS = 10;
const INITIAL_POLL_MS = 50;
const MAX_POLL_MS = 100;

export class HostStartupTimeoutError extends Error {
  override readonly name = "HostStartupTimeoutError";
  constructor(message = "host startup timed out") {
    super(message);
  }
}

export type HostRefusalCode = "data_dir_in_use" | "store_unsupported" | "exit_error";

export class HostRefusedStartError extends Error {
  override readonly name = "HostRefusedStartError";
  constructor(
    readonly reason: HostRefusalCode,
    message: string,
  ) {
    super(message);
  }
}

export interface EnsureHostResult {
  readonly started: boolean;
  readonly logPath?: string;
}

export interface HostLifecycleClock {
  now(): number;
  sleep(ms: number): Promise<void>;
}

const systemClock: HostLifecycleClock = {
  now: () => Date.now(),
  sleep: (ms) => new Promise((resolve) => setTimeout(resolve, ms)),
};

export type SpawnHostFn = (command: string, args: readonly string[], options: SpawnOptions) => ChildProcess;

export interface HostLifecycleDeps {
  readonly dataDir: string;
  resolveHostBinary(): string;
  validateExecutable(hostPath: string): Promise<void>;
  openHostLog(dataDir: string): Promise<HostLogHandle>;
  probeHost(dataDir: string): Promise<void>;
  spawnHost: SpawnHostFn;
  env?: Readonly<Record<string, string | undefined>>;
  /** The PATH the host should run with (cached by the caller); only awaited right before a spawn. */
  resolvePath?: () => Promise<string | undefined>;
  clock?: HostLifecycleClock;
  startupDeadlineMs?: number;
}

export function isFatalLifecycleError(err: unknown): boolean {
  return err instanceof UntrustedHostError || err instanceof UnsafeExecutableError || err instanceof HostRefusedStartError;
}

export class HostLifecycle {
  private readonly clock: HostLifecycleClock;
  private readonly deadlineMs: number;
  private inFlight: Promise<EnsureHostResult> | null = null;

  constructor(private readonly deps: HostLifecycleDeps) {
    this.clock = deps.clock ?? systemClock;
    this.deadlineMs = deps.startupDeadlineMs ?? STARTUP_DEADLINE_MS;
  }

  /**
   * Ensures a trusted local host is running and accepting connections in `dataDir`.
   * Deduplicates concurrent callers so simultaneous requests share one launch.
   */
  ensureHost(): Promise<EnsureHostResult> {
    if (this.inFlight) return this.inFlight;
    const run = this.ensureHostInternal().finally(() => {
      if (this.inFlight === run) this.inFlight = null;
    });
    this.inFlight = run;
    return run;
  }

  private async ensureHostInternal(): Promise<EnsureHostResult> {
    try {
      await this.deps.probeHost(this.deps.dataDir);
      return { started: false };
    } catch (err) {
      if (!(err instanceof HostNotRunningError)) throw err;
    }

    const hostBinary = this.deps.resolveHostBinary();
    await this.deps.validateExecutable(hostBinary);

    const logHandle = await this.deps.openHostLog(this.deps.dataDir);
    let hostEnv: Readonly<Record<string, string | undefined>>;
    try {
      const baseEnv = this.deps.env ?? process.env;
      const resolvedPath = this.deps.resolvePath ? await this.deps.resolvePath() : undefined;
      hostEnv = resolvedPath === undefined ? baseEnv : { ...baseEnv, PATH: resolvedPath };
    } catch (err) {
      await logHandle.close();
      throw err;
    }
    let child: ChildProcess;
    let spawnError: Error | null = null;
    let exitCode: number | null = null;
    try {
      child = this.deps.spawnHost(hostBinary, ["serve", "--app-idle-grace"], {
        cwd: this.deps.dataDir,
        env: hostEnvironment(hostEnv, this.deps.dataDir),
        detached: true,
        shell: false,
        stdio: ["ignore", logHandle.fd, logHandle.fd],
      });
      child.once("error", (err) => {
        spawnError = err;
      });
      child.once("exit", (code) => {
        exitCode = code ?? 1;
      });
      child.unref?.();
    } finally {
      await logHandle.close();
    }

    const startedAt = this.clock.now();
    const deadline = startedAt + this.deadlineMs;
    let pollMs = INITIAL_POLL_MS;
    let exitPolls = 0;

    for (;;) {
      try {
        await this.deps.probeHost(this.deps.dataDir);
        return { started: true, logPath: logHandle.logPath };
      } catch (err) {
        if (!(err instanceof HostNotRunningError)) throw err;
      }

      if (spawnError) throw spawnError;

      if (exitCode !== null) {
        exitPolls++;
        if (exitCode === EXIT_DATA_DIR_IN_USE) {
          if (exitPolls >= EXIT_SETTLE_POLLS) {
            throw new HostRefusedStartError("data_dir_in_use", "data directory in use");
          }
        } else if (exitCode === EXIT_STORE_UNSUPPORTED) {
          throw new HostRefusedStartError("store_unsupported", "data directory schema not supported");
        } else if (exitCode !== 0 && exitPolls >= EXIT_SETTLE_POLLS) {
          throw new HostRefusedStartError("exit_error", `host exited with code ${exitCode}`);
        }
      }

      const remaining = deadline - this.clock.now();
      if (remaining <= 0) {
        throw new HostStartupTimeoutError();
      }
      await this.clock.sleep(Math.min(pollMs, remaining));
      pollMs = Math.min(MAX_POLL_MS, pollMs * 2);
    }
  }
}

export function createDefaultHostLifecycle(options: {
  dataDir: string;
  isPackaged: boolean;
  resourcesPath: string;
  appPath: string;
  resolveBinaryPath: (loc: { isPackaged: boolean; resourcesPath: string; appPath: string }) => string;
  resolvePath?: () => Promise<string | undefined>;
}): HostLifecycle {
  return new HostLifecycle({
    dataDir: options.dataDir,
    resolveHostBinary: () => options.resolveBinaryPath(options),
    validateExecutable,
    openHostLog,
    probeHost: (dir) => probeHost(dir),
    spawnHost: (cmd, args, opts) => spawn(cmd, [...args], opts),
    resolvePath: options.resolvePath,
  });
}
