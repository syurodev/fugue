// DA-07 & DA-E08 tests for main-process host binary validation, private logs,
// filtered environment, detached spawn, and bounded 10s readiness wait.

import { EventEmitter } from "node:events";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { HostNotRunningError, probeHost, UntrustedHostError } from "../hostlink/socket";
import { shortTmpDir } from "../testing/fakeHost";
import {
  type ExecutableStat,
  type ExecutableTrustEnv,
  lookupTrustedGroup,
  resolveHostBinaryPath,
  UnsafeExecutableError,
  validateExecutable,
  WritableExecutableError,
} from "./hostExecutable";
import {
  createDefaultHostLifecycle,
  EXIT_DATA_DIR_IN_USE,
  EXIT_STORE_UNSUPPORTED,
  HostLifecycle,
  HostRefusedStartError,
  HostStartupTimeoutError,
  STARTUP_DEADLINE_MS,
} from "./hostLifecycle";
import { ensurePrivateDir, hostEnvironment, openHostLog } from "./hostLog";

const tempDirs: string[] = [];

function makeTempDir(prefix = "fg-life-"): string {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), prefix));
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  for (const dir of tempDirs.splice(0)) {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

describe("resolveHostBinaryPath", () => {
  it("resolves ../bin/fugue in dev mode and resourcesPath/fugue when packaged", () => {
    expect(resolveHostBinaryPath({ isPackaged: false, resourcesPath: "/opt/Fugue/resources", appPath: "/repo/desktop" })).toBe(path.resolve("/repo/bin/fugue"));
    expect(resolveHostBinaryPath({ isPackaged: true, resourcesPath: "/opt/Fugue/resources", appPath: "/opt/Fugue/resources/app.asar" })).toBe(
      "/opt/Fugue/resources/fugue",
    );
  });
});

describe("validateExecutable (ES-05)", () => {
  const S_DIR = 0o040000;
  const S_REG = 0o100000;
  const S_LNK = 0o120000;
  const UID = 1000;
  const GID = 1000;

  function fakeTrust(stats: Record<string, ExecutableStat>, opts: { platform?: NodeJS.Platform; trustedGid?: number } = {}): ExecutableTrustEnv {
    return {
      platform: opts.platform ?? "linux",
      uid: UID,
      gid: GID,
      trustedGroup: async () => opts.trustedGid ?? GID,
      lstat: async (p) => {
        const found = stats[p];
        if (!found) throw Object.assign(new Error("ENOENT"), { code: "ENOENT" });
        return found;
      },
      realpath: async (p) => p,
    };
  }

  const baseTree: Record<string, ExecutableStat> = {
    "/": { uid: 0, gid: 0, mode: S_DIR | 0o755 },
    "/app": { uid: UID, gid: GID, mode: S_DIR | 0o700 },
    "/app/fugue": { uid: UID, gid: GID, mode: S_REG | 0o700 },
  };

  it("accepts a private user-owned executable, own-private-group 0775, and root-owned 0755 (.deb)", async () => {
    await expect(validateExecutable("/app/fugue", fakeTrust(baseTree))).resolves.toBeUndefined();
    const ownGroup = {
      ...baseTree,
      "/app": { uid: UID, gid: GID, mode: S_DIR | 0o775 },
      "/app/fugue": { uid: UID, gid: GID, mode: S_REG | 0o775 },
    };
    await expect(validateExecutable("/app/fugue", fakeTrust(ownGroup, { trustedGid: GID }))).resolves.toBeUndefined();

    const debRootOwned = {
      "/": { uid: 0, gid: 0, mode: S_DIR | 0o755 },
      "/opt": { uid: 0, gid: 0, mode: S_DIR | 0o755 },
      "/opt/Fugue": { uid: 0, gid: 0, mode: S_DIR | 0o755 },
      "/opt/Fugue/resources": { uid: 0, gid: 0, mode: S_DIR | 0o755 },
      "/opt/Fugue/resources/fugue": { uid: 0, gid: 0, mode: S_REG | 0o755 },
    };
    await expect(validateExecutable("/opt/Fugue/resources/fugue", fakeTrust(debRootOwned))).resolves.toBeUndefined();
  });

  it("refuses world-writable, shared/root-group-writable, non-executable, other-user owner, symlinks, and writable ancestors", async () => {
    await expect(
      validateExecutable("/app/fugue", fakeTrust({ ...baseTree, "/app/fugue": { uid: UID, gid: GID, mode: S_REG | 0o777 } })),
    ).rejects.toBeInstanceOf(WritableExecutableError);

    await expect(
      validateExecutable("/app/fugue", fakeTrust({ ...baseTree, "/app/fugue": { uid: UID, gid: 20, mode: S_REG | 0o775 } }, { trustedGid: -1 })),
    ).rejects.toMatchObject({ fix: "chmod 755 /app /app/fugue" });

    await expect(
      validateExecutable("/app/fugue", fakeTrust({ ...baseTree, "/app/fugue": { uid: UID, gid: GID, mode: S_REG | 0o600 } })),
    ).rejects.toBeInstanceOf(UnsafeExecutableError);

    await expect(
      validateExecutable("/app/fugue", fakeTrust({ ...baseTree, "/app/fugue": { uid: 2000, gid: 2000, mode: S_REG | 0o755 } })),
    ).rejects.toBeInstanceOf(UnsafeExecutableError);

    await expect(
      validateExecutable(
        "/opt/Fugue/resources/fugue",
        fakeTrust({
          "/": { uid: 0, gid: 0, mode: S_DIR | 0o755 },
          "/opt": { uid: 0, gid: 0, mode: S_DIR | 0o755 },
          "/opt/Fugue": { uid: 0, gid: 0, mode: S_DIR | 0o755 },
          "/opt/Fugue/resources": { uid: 0, gid: 0, mode: S_DIR | 0o755 },
          "/opt/Fugue/resources/fugue": { uid: 0, gid: 0, mode: S_REG | 0o775 },
        }),
      ),
    ).rejects.toBeInstanceOf(WritableExecutableError);

    await expect(
      validateExecutable(
        "/opt/Fugue/resources/fugue",
        fakeTrust({
          "/": { uid: 0, gid: 0, mode: S_DIR | 0o755 },
          "/opt": { uid: 0, gid: 0, mode: S_DIR | 0o755 },
          "/opt/Fugue": { uid: 0, gid: 0, mode: S_DIR | 0o755 },
          "/opt/Fugue/resources": { uid: 0, gid: 0, mode: S_DIR | 0o777 },
          "/opt/Fugue/resources/fugue": { uid: 0, gid: 0, mode: S_REG | 0o755 },
        }),
      ),
    ).rejects.toBeInstanceOf(WritableExecutableError);

    await expect(
      validateExecutable("/app/fugue", fakeTrust({ ...baseTree, "/app/fugue": { uid: UID, gid: GID, mode: S_LNK | 0o777 } })),
    ).rejects.toBeInstanceOf(UnsafeExecutableError);

    const writableAncestor = {
      "/": { uid: 0, gid: 0, mode: S_DIR | 0o755 },
      "/shared": { uid: 0, gid: 0, mode: S_DIR | 0o777 },
      "/shared/app": { uid: UID, gid: GID, mode: S_DIR | 0o700 },
      "/shared/app/fugue": { uid: UID, gid: GID, mode: S_REG | 0o700 },
    };
    await expect(validateExecutable("/shared/app/fugue", fakeTrust(writableAncestor))).rejects.toBeInstanceOf(UnsafeExecutableError);

    const stickyAncestor = {
      ...writableAncestor,
      "/shared": { uid: 0, gid: 0, mode: S_DIR | 0o1777 },
    };
    await expect(validateExecutable("/shared/app/fugue", fakeTrust(stickyAncestor))).resolves.toBeUndefined();
  });

  it("accepts the packaged app in /Applications (root:admin 0775) on macOS only, and not an admin-writable app directory", async () => {
    const S = { staffGid: 20, adminGid: 80 };
    const installed = {
      "/": { uid: 0, gid: 0, mode: S_DIR | 0o755 },
      "/Applications": { uid: 0, gid: S.adminGid, mode: S_DIR | 0o775 },
      "/Applications/Fugue.app": { uid: UID, gid: S.adminGid, mode: S_DIR | 0o755 },
      "/Applications/Fugue.app/Contents": { uid: UID, gid: S.adminGid, mode: S_DIR | 0o755 },
      "/Applications/Fugue.app/Contents/Resources": { uid: UID, gid: S.adminGid, mode: S_DIR | 0o755 },
      "/Applications/Fugue.app/Contents/Resources/fugue": { uid: UID, gid: S.adminGid, mode: S_REG | 0o755 },
    };
    const host = "/Applications/Fugue.app/Contents/Resources/fugue";
    // macOS: the user's own group is staff, so no group is trusted (-1).
    await expect(validateExecutable(host, fakeTrust(installed, { platform: "darwin", trustedGid: -1 }))).resolves.toBeUndefined();
    // The same tree is refused on Linux: the exception is macOS and root:admin only.
    await expect(validateExecutable(host, fakeTrust(installed, { platform: "linux", trustedGid: -1 }))).rejects.toBeInstanceOf(UnsafeExecutableError);
    // A user-owned admin-group ancestor stays refused.
    const userOwned = { ...installed, "/Applications": { uid: UID, gid: S.adminGid, mode: S_DIR | 0o775 } };
    await expect(validateExecutable(host, fakeTrust(userOwned, { platform: "darwin", trustedGid: -1 }))).rejects.toBeInstanceOf(UnsafeExecutableError);
    // The host's own directory is never excused, even root:admin.
    const adminDir = { ...installed, "/Applications/Fugue.app/Contents/Resources": { uid: 0, gid: S.adminGid, mode: S_DIR | 0o775 } };
    await expect(validateExecutable(host, fakeTrust(adminDir, { platform: "darwin", trustedGid: -1 }))).rejects.toBeInstanceOf(WritableExecutableError);
  });

  it("fails closed on unsupported platforms", async () => {
    await expect(validateExecutable("/app/fugue", fakeTrust(baseTree, { platform: "win32" }))).rejects.toBeInstanceOf(UnsafeExecutableError);
  });

  it.each([
    ["empty members", "alice:x:1000:", 1000, "alice", 1000],
    ["only the user", "alice:x:1000:alice", 1000, "alice", 1000],
    ["user plus another", "alice:x:1000:alice,bob", 1000, "alice", -1],
    ["only another user", "alice:x:1000:bob", 1000, "alice", -1],
    ["wrong gid", "alice:x:1000:alice", 20, "alice", -1],
    ["unknown username", "alice:x:1000:alice", 1000, null, -1],
    ["stray comma and whitespace", "alice:x:1000: alice ,", 1000, "alice", 1000],
  ] as const)("lookupTrustedGroup: %s", async (_name, line, gid, username, want) => {
    const groupFile = async () => `staff:x:20:alice,bob\n${line}\n`;
    await expect(lookupTrustedGroup(1000, gid, groupFile, () => username)).resolves.toBe(want);
  });

  it("validateExecutable accepts a 0775 chain only when the group is trusted, never when o+w", async () => {
    const chain = (dirMode: number) => ({
      "/": { uid: 0, gid: 0, mode: S_DIR | 0o755 },
      "/app": { uid: UID, gid: GID, mode: S_DIR | dirMode },
      "/app/bin": { uid: UID, gid: GID, mode: S_DIR | dirMode },
      "/app/bin/fugue": { uid: UID, gid: GID, mode: S_REG | 0o775 },
    });
    await expect(validateExecutable("/app/bin/fugue", fakeTrust(chain(0o775), { trustedGid: GID }))).resolves.toBeUndefined();
    await expect(validateExecutable("/app/bin/fugue", fakeTrust(chain(0o775), { trustedGid: -1 }))).rejects.toThrow(
      "writable host executable ancestor without sticky bit: /app",
    );
    await expect(validateExecutable("/app/bin/fugue", fakeTrust(chain(0o777), { trustedGid: GID }))).rejects.toBeInstanceOf(UnsafeExecutableError);
  });
});

describe("hostEnvironment and private host logs (0700 / 0600)", () => {
  it("strips secrets and forwards only allowlisted variables plus SYNX_FUGUE_DATA_DIR", () => {
    const env = hostEnvironment(
      {
        HOME: "/home/alice",
        PATH: "/usr/bin",
        SECRET_TOKEN: "should-not-leak",
        ANTHROPIC_API_KEY: "sk-ant-secret",
        SYNX_FUGUE_DATA_DIR: "/other/dir",
      },
      "/safe/data",
    );
    expect(env).toEqual({
      HOME: "/home/alice",
      PATH: "/usr/bin",
      SYNX_FUGUE_DATA_DIR: "/safe/data",
    });
  });

  it("creates 0700 data/logs dirs and 0600 log files, pruning older logs beyond 5", async () => {
    const root = makeTempDir();
    const dataDir = path.join(root, "data");
    const paths: string[] = [];
    for (let i = 0; i < 7; i++) {
      const h = await openHostLog(dataDir);
      paths.push(h.logPath);
      expect(fs.statSync(h.logPath).mode & 0o777).toBe(0o600);
      await h.close();
    }
    expect(fs.statSync(dataDir).mode & 0o777).toBe(0o700);
    expect(fs.statSync(path.join(dataDir, "logs")).mode & 0o777).toBe(0o700);
    const remaining = fs.readdirSync(path.join(dataDir, "logs")).sort();
    expect(remaining).toEqual(["host-3.log", "host-4.log", "host-5.log", "host-6.log", "host-7.log"]);
  });

  it("rejects loose directory permissions or symlinked directories", async () => {
    const root = makeTempDir();
    const loose = path.join(root, "loose");
    fs.mkdirSync(loose, { mode: 0o755 });
    fs.chmodSync(loose, 0o755);
    await expect(ensurePrivateDir(loose)).rejects.toBeInstanceOf(UntrustedHostError);

    const target = path.join(root, "real");
    fs.mkdirSync(target, { mode: 0o700 });
    const link = path.join(root, "link");
    fs.symlinkSync(target, link);
    await expect(ensurePrivateDir(link)).rejects.toBeInstanceOf(UntrustedHostError);
  });
});

describe("HostLifecycle autostart and readiness wait (DA-07, DA-E08)", () => {
  function fakeClock() {
    let time = 0;
    const sleeps: number[] = [];
    return {
      clock: {
        now: () => time,
        sleep: async (ms: number) => {
          sleeps.push(ms);
          time += ms;
        },
      },
      sleeps,
    };
  }

  class FakeChild extends EventEmitter {
    unrefCalled = false;
    unref(): this {
      this.unrefCalled = true;
      return this;
    }
  }

  it("does not spawn when a trusted host is already running", async () => {
    let spawned = 0;
    const life = new HostLifecycle({
      dataDir: "/tmp/data",
      resolveHostBinary: () => "/app/fugue",
      validateExecutable: async () => undefined,
      openHostLog: async () => ({ fd: 10, logPath: "/tmp/data/logs/host-1.log", close: async () => undefined }),
      probeHost: async () => undefined,
      spawnHost: () => {
        spawned++;
        return new FakeChild() as never;
      },
    });
    await expect(life.ensureHost()).resolves.toEqual({ started: false });
    expect(spawned).toBe(0);
  });

  it("spawns fugue serve --app-idle-grace with shell: false, closes log fd, and waits until ready", async () => {
    const dataDir = makeTempDir();
    fs.chmodSync(dataDir, 0o700);
    let probes = 0;
    let spawnArgs: { cmd: string; args: readonly string[]; shell: unknown; detached: unknown; env: Record<string, string | undefined> | undefined } | null =
      null;
    let logClosed = false;
    const child = new FakeChild();
    const { clock } = fakeClock();

    const life = new HostLifecycle({
      dataDir,
      resolveHostBinary: () => "/app/fugue",
      validateExecutable: async () => undefined,
      openHostLog: async () => ({
        fd: 42,
        logPath: path.join(dataDir, "logs/host-1.log"),
        close: async () => {
          logClosed = true;
        },
      }),
      probeHost: async () => {
        probes++;
        if (probes < 4) throw new HostNotRunningError("not ready yet");
      },
      spawnHost: (cmd, args, opts) => {
        spawnArgs = { cmd, args, shell: opts.shell, detached: opts.detached, env: opts.env };
        return child as never;
      },
      env: { HOME: "/home/u", SECRET: "nope" },
      clock,
    });

    const result = await life.ensureHost();
    expect(result.started).toBe(true);
    expect(logClosed).toBe(true);
    expect(child.unrefCalled).toBe(true);
    expect(spawnArgs).toEqual({
      cmd: "/app/fugue",
      args: ["serve", "--app-idle-grace"],
      shell: false,
      detached: true,
      env: { HOME: "/home/u", SYNX_FUGUE_DATA_DIR: dataDir },
    });
  });

  it("passes the resolved PATH to the host and keeps the allowlist", async () => {
    let probes = 0;
    let spawnEnv: unknown;
    const { clock } = fakeClock();
    const life = new HostLifecycle({
      dataDir: "/tmp/data",
      resolveHostBinary: () => "/app/fugue",
      validateExecutable: async () => undefined,
      openHostLog: async () => ({ fd: 10, logPath: "/tmp/data/logs/host-1.log", close: async () => undefined }),
      probeHost: async () => {
        probes++;
        if (probes <= 1) throw new HostNotRunningError("starting");
      },
      spawnHost: (_cmd, _args, opts) => {
        spawnEnv = opts.env;
        return new FakeChild() as never;
      },
      env: { PATH: "/usr/bin:/bin", SECRET: "nope" },
      resolvePath: async () => "/opt/homebrew/bin:/usr/bin:/bin",
      clock,
    });
    await life.ensureHost();
    expect(spawnEnv).toEqual({ PATH: "/opt/homebrew/bin:/usr/bin:/bin", SYNX_FUGUE_DATA_DIR: "/tmp/data" });
  });

  it("deduplicates concurrent ensureHost calls onto one launch", async () => {
    let spawns = 0;
    let probes = 0;
    const { clock } = fakeClock();
    const life = new HostLifecycle({
      dataDir: "/tmp/data",
      resolveHostBinary: () => "/app/fugue",
      validateExecutable: async () => undefined,
      openHostLog: async () => ({ fd: 10, logPath: "/tmp/data/logs/host-1.log", close: async () => undefined }),
      probeHost: async () => {
        probes++;
        if (probes <= 2) throw new HostNotRunningError("starting");
      },
      spawnHost: () => {
        spawns++;
        return new FakeChild() as never;
      },
      clock,
    });

    const [a, b] = await Promise.all([life.ensureHost(), life.ensureHost()]);
    expect(a.started).toBe(true);
    expect(b.started).toBe(true);
    expect(spawns).toBe(1);
  });

  it("fails closed without spawning when discovery or binary is untrusted", async () => {
    let spawns = 0;
    const untrustedProbe = new HostLifecycle({
      dataDir: "/tmp/data",
      resolveHostBinary: () => "/app/fugue",
      validateExecutable: async () => undefined,
      openHostLog: async () => ({ fd: 10, logPath: "/tmp/data/logs/host-1.log", close: async () => undefined }),
      probeHost: async () => {
        throw new UntrustedHostError("not_private_directory", "bad");
      },
      spawnHost: () => {
        spawns++;
        return new FakeChild() as never;
      },
    });
    await expect(untrustedProbe.ensureHost()).rejects.toBeInstanceOf(UntrustedHostError);
    expect(spawns).toBe(0);

    const unsafeBinary = new HostLifecycle({
      dataDir: "/tmp/data",
      resolveHostBinary: () => "/app/fugue",
      validateExecutable: async () => {
        throw new WritableExecutableError("/app/fugue");
      },
      openHostLog: async () => ({ fd: 10, logPath: "/tmp/data/logs/host-1.log", close: async () => undefined }),
      probeHost: async () => {
        throw new HostNotRunningError("absent");
      },
      spawnHost: () => {
        spawns++;
        return new FakeChild() as never;
      },
    });
    await expect(unsafeBinary.ensureHost()).rejects.toBeInstanceOf(WritableExecutableError);
    expect(spawns).toBe(0);
  });

  it("times out after the bounded 10s deadline when host never becomes ready", async () => {
    const { clock, sleeps } = fakeClock();
    const life = new HostLifecycle({
      dataDir: "/tmp/data",
      resolveHostBinary: () => "/app/fugue",
      validateExecutable: async () => undefined,
      openHostLog: async () => ({ fd: 10, logPath: "/tmp/data/logs/host-1.log", close: async () => undefined }),
      probeHost: async () => {
        throw new HostNotRunningError("never ready");
      },
      spawnHost: () => new FakeChild() as never,
      clock,
    });

    await expect(life.ensureHost()).rejects.toBeInstanceOf(HostStartupTimeoutError);
    expect(sleeps.reduce((a, b) => a + b, 0)).toBe(STARTUP_DEADLINE_MS);
  });

  it("reports typed refusal when launched host exits with data_dir_in_use or store_unsupported", async () => {
    for (const [code, reason] of [
      [EXIT_DATA_DIR_IN_USE, "data_dir_in_use"],
      [EXIT_STORE_UNSUPPORTED, "store_unsupported"],
    ] as const) {
      const { clock } = fakeClock();
      const child = new FakeChild();
      const life = new HostLifecycle({
        dataDir: "/tmp/data",
        resolveHostBinary: () => "/app/fugue",
        validateExecutable: async () => undefined,
        openHostLog: async () => ({ fd: 10, logPath: "/tmp/data/logs/host-1.log", close: async () => undefined }),
        probeHost: async () => {
          throw new HostNotRunningError("absent");
        },
        spawnHost: () => {
          queueMicrotask(() => child.emit("exit", code));
          return child as never;
        },
        clock,
      });

      await expect(life.ensureHost()).rejects.toMatchObject({
        name: HostRefusedStartError.name,
        reason,
      });
    }
  });

  it("spawns a real detached executable, writes 0600 host log, and passes ES-05 probeHost", async () => {
    const root = fs.mkdtempSync(path.join(shortTmpDir(), "fg-real-"));
    tempDirs.push(root);
    fs.chmodSync(root, 0o700);
    const binDir = path.join(root, "bin");
    fs.mkdirSync(binDir, { mode: 0o700 });
    fs.chmodSync(binDir, 0o700);
    const dataDir = path.join(root, "data");
    const pidFile = path.join(root, "child.pid");
    const hostBin = path.join(binDir, "fugue");

    // Fake `fugue serve --app-idle-grace` script executed via node.
    const script = [
      "#!/bin/sh",
      `exec "${process.execPath}" -e '`,
      'const fs = require("node:fs");',
      'const net = require("node:net");',
      'const path = require("node:path");',
      "const dataDir = process.env.SYNX_FUGUE_DATA_DIR;",
      'const sock = path.join(dataDir, "s");',
      `fs.writeFileSync(${JSON.stringify(pidFile)}, String(process.pid));`,
      'console.log("args=" + JSON.stringify(process.argv.slice(1)));',
      'console.error("has_secret=" + ("SECRET_KEY" in process.env));',
      "const srv = net.createServer((c) => c.end());",
      "srv.listen(sock, () => {",
      "  fs.chmodSync(sock, 0o600);",
      '  fs.writeFileSync(path.join(dataDir, "host.json"), JSON.stringify({ pid: process.pid, socket_path: sock }), { mode: 0o600 });',
      "});",
      "setTimeout(() => process.exit(0), 15000);",
      `' "$@"`,
      "",
    ].join("\n");
    fs.writeFileSync(hostBin, script, { mode: 0o700 });
    fs.chmodSync(hostBin, 0o700);

    let childPid: number | null = null;
    try {
      const life = createDefaultHostLifecycle({
        dataDir,
        isPackaged: true,
        resourcesPath: binDir,
        appPath: root,
        resolveBinaryPath: (loc) => path.join(loc.resourcesPath, "fugue"),
      });
      const result = await life.ensureHost();
      expect(result.started).toBe(true);
      expect(result.logPath).toBeDefined();
      await expect(probeHost(dataDir)).resolves.toBeUndefined();

      const rawPid = fs.readFileSync(pidFile, "utf8").trim();
      childPid = Number(rawPid);
      const logContent = fs.readFileSync(result.logPath as string, "utf8");
      expect(logContent).toContain('args=["serve","--app-idle-grace"]');
      expect(logContent).toContain("has_secret=false");
      expect(fs.statSync(result.logPath as string).mode & 0o777).toBe(0o600);
    } finally {
      if (childPid && Number.isSafeInteger(childPid)) {
        try {
          process.kill(childPid, "SIGTERM");
        } catch {
          // already exited
        }
      }
    }
  });
});
