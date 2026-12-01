// Tests for app-background preference marker, single-owner background lock,
// and BackgroundController lease lifecycle (DA-07).

import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { UntrustedHostError } from "../hostlink/socket";
import { BackgroundController, BackgroundOwnedError, isBackgroundEnabled, setBackgroundEnabled, tryAcquireBackgroundLock } from "./background";

const tempDirs: string[] = [];

function makePrivateDataDir(): string {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "fg-bg-"));
  fs.chmodSync(dir, 0o700);
  tempDirs.push(dir);
  return dir;
}

afterEach(() => {
  for (const dir of tempDirs.splice(0)) {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

describe("background preference marker (0700/0600)", () => {
  it("defaults to false and toggles atomically", async () => {
    const dir = makePrivateDataDir();
    await expect(isBackgroundEnabled(dir)).resolves.toBe(false);
    await setBackgroundEnabled(dir, true);
    await expect(isBackgroundEnabled(dir)).resolves.toBe(true);
    expect(fs.statSync(path.join(dir, "background.enabled")).mode & 0o777).toBe(0o600);
    await setBackgroundEnabled(dir, false);
    await expect(isBackgroundEnabled(dir)).resolves.toBe(false);
  });

  it("refuses symlinked or loose-permission markers", async () => {
    const dir = makePrivateDataDir();
    const target = path.join(dir, "other");
    fs.writeFileSync(target, "", { mode: 0o600 });
    fs.symlinkSync(target, path.join(dir, "background.enabled"));
    await expect(isBackgroundEnabled(dir)).rejects.toBeInstanceOf(UntrustedHostError);
  });
});

describe("single-owner background lock", () => {
  it("grants lock to one live owner, rejects a second, recovers stale locks, and releases", async () => {
    const dir = makePrivateDataDir();
    const lock1 = await tryAcquireBackgroundLock(dir, { pid: 101, isPidAlive: (p) => p === 101 });
    await expect(tryAcquireBackgroundLock(dir, { pid: 102, isPidAlive: (p) => p === 101 })).rejects.toBeInstanceOf(BackgroundOwnedError);

    // If PID 101 is dead, a new owner recovers the stale lock.
    const lock2 = await tryAcquireBackgroundLock(dir, { pid: 102, isPidAlive: () => false });
    await lock1.release(); // does not delete lock2's file since PID 102 owns it
    expect(fs.existsSync(path.join(dir, "background.lock"))).toBe(true);
    await lock2.release();
    expect(fs.existsSync(path.join(dir, "background.lock"))).toBe(false);
  });
});

describe("BackgroundController", () => {
  it("acquires background lease when enabled and releases it when preference is disabled", async () => {
    const dir = makePrivateDataDir();
    await setBackgroundEnabled(dir, true);
    const transitions: boolean[] = [];
    let noWindowQuits = 0;

    const controller = new BackgroundController({
      dataDir: dir,
      isBackgroundEnabled,
      acquireLock: (d) => tryAcquireBackgroundLock(d),
      setBackgroundLease: (enabled) => transitions.push(enabled),
      onDisabledWithNoWindows: () => {
        noWindowQuits++;
      },
      pollIntervalMs: 25,
    });

    await expect(controller.start()).resolves.toBe(true);
    expect(controller.isActive()).toBe(true);
    expect(transitions).toEqual([true]);

    await setBackgroundEnabled(dir, false);
    await controller.sync();
    expect(controller.isActive()).toBe(false);
    expect(transitions).toEqual([true, false]);
    expect(noWindowQuits).toBe(1);

    await controller.stop();
  });
});
