// Resolves and validates the `fugue` host binary before spawning it (DA-07,
// ES-05). Mirrors ui/internal/hostconn/executable_unix.go: no PATH fallback,
// fails closed on symlinks, wrong ownership, or group/other-writable dirs.

import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const S_IFMT = 0o170000;
const S_IFDIR = 0o040000;
const S_IFREG = 0o100000;
const S_IFLNK = 0o120000;
const MODE_STICKY = 0o1000;
// On macOS /Applications is root:admin 0775 and no sticky bit. Members of
// admin can become root with sudo, so a root-owned directory of that group is
// as trusted as a root-owned one. Only ancestors get this: the directory of
// the host binary and the binary itself must still be private.
const DARWIN_ADMIN_GID = 80;

export interface ExecutableStat {
  readonly uid: number;
  readonly gid: number;
  readonly mode: number;
}

export interface ExecutableTrustEnv {
  readonly platform: NodeJS.Platform;
  readonly uid: number;
  readonly gid: number;
  trustedGroup(): Promise<number>;
  lstat(p: string): Promise<ExecutableStat>;
  realpath(p: string): Promise<string>;
}

export class UnsafeExecutableError extends Error {
  override readonly name: string = "UnsafeExecutableError";
}

export class WritableExecutableError extends UnsafeExecutableError {
  override readonly name = "WritableExecutableError";
  readonly fix: string;

  constructor(readonly executablePath: string) {
    const fix = `chmod 755 ${path.dirname(executablePath)} ${executablePath}`;
    super(`unsafe host executable (${executablePath}): run ${fix}`);
    this.fix = fix;
  }
}

export interface HostBinaryLocation {
  readonly isPackaged: boolean;
  readonly resourcesPath: string;
  readonly appPath: string;
}

/**
 * Resolves the bundled or sibling `fugue` binary without consulting PATH:
 * - packaged: `<process.resourcesPath>/fugue` (from electron-builder extraResources)
 * - dev: `<appPath>/../bin/fugue`
 */
export function resolveHostBinaryPath(location: HostBinaryLocation): string {
  if (location.isPackaged) {
    return path.join(location.resourcesPath, "fugue");
  }
  return path.resolve(location.appPath, "..", "bin", "fugue");
}

function toStat(st: fs.Stats): ExecutableStat {
  return { uid: st.uid, gid: st.gid, mode: st.mode };
}

/**
 * Returns the user's primary gid when it is the user's own private group, and
 * -1 otherwise. A group qualifies when its name equals the username, its gid
 * equals the process gid, and its member list is empty or names only the user
 * (`alice:x:1000:` and `alice:x:1000:alice` are both the user-private-group
 * scheme; Ubuntu `adduser` writes the latter). Members are trimmed and empty
 * entries from stray commas ignored. Any other member disqualifies the group,
 * as does a shared primary group such as macOS `staff`: group-writable would
 * then mean writable by someone else.
 *
 * Same rule as the Go client's trustedGroup
 * (ui/internal/hostconn/executable_unix.go), except that Go trusts a group by
 * name and gid without reading its members. This is deliberately stricter: the
 * member list is cheap to read here and a group shared with another user must
 * not make a group-writable host binary trusted.
 */
export async function lookupTrustedGroup(
  uid: number,
  gid: number,
  readGroupFile: () => Promise<string> = () => fs.promises.readFile("/etc/group", "utf8"),
  usernameOf: (u: number) => string | null = (u) => {
    try {
      const info = os.userInfo();
      return info.uid === u ? info.username : null;
    } catch {
      return null;
    }
  },
): Promise<number> {
  const username = usernameOf(uid);
  if (!username) return -1;
  try {
    const text = await readGroupFile();
    for (const line of text.split("\n")) {
      if (!line || line.startsWith("#")) continue;
      const [name, , gidStr, members] = line.split(":");
      if (name !== username || Number(gidStr) !== gid) continue;
      const others = (members ?? "")
        .split(",")
        .map((m) => m.trim())
        .filter((m) => m !== "" && m !== username);
      if (others.length === 0) return gid;
    }
  } catch {
    return -1;
  }
  return -1;
}

export const realExecutableTrustEnv: ExecutableTrustEnv = {
  platform: process.platform,
  uid: typeof process.getuid === "function" ? process.getuid() : -1,
  gid: typeof process.getgid === "function" ? process.getgid() : -1,
  trustedGroup: () => {
    const uid = typeof process.getuid === "function" ? process.getuid() : -1;
    const gid = typeof process.getgid === "function" ? process.getgid() : -1;
    return lookupTrustedGroup(uid, gid);
  },
  async lstat(p) {
    return toStat(await fs.promises.lstat(p));
  },
  realpath(p) {
    return fs.promises.realpath(p);
  },
};

function writableByOthers(mode: number, fileGid: number, trustedGid: number): boolean {
  const perm = mode & 0o777;
  return (perm & 0o002) !== 0 || ((perm & 0o020) !== 0 && fileGid !== trustedGid);
}

async function validateAncestors(dir: string, env: ExecutableTrustEnv, trustedGid: number): Promise<void> {
  const real = await env.realpath(dir);
  let parent = path.dirname(real);
  for (;;) {
    const st = await env.lstat(parent);
    if ((st.mode & S_IFMT) !== S_IFDIR || (st.uid !== env.uid && st.uid !== 0)) {
      throw new UnsafeExecutableError(`unsafe host executable ancestor: ${parent}`);
    }
    const rootAdminGroup = env.platform === "darwin" && st.uid === 0 && st.gid === DARWIN_ADMIN_GID;
    const groupTrusted = rootAdminGroup ? st.gid : trustedGid;
    if (writableByOthers(st.mode, st.gid, groupTrusted) && (st.mode & MODE_STICKY) === 0) {
      throw new UnsafeExecutableError(`writable host executable ancestor without sticky bit: ${parent}`);
    }
    const next = path.dirname(parent);
    if (next === parent) return;
    parent = next;
  }
}

async function validateEntries(hostPath: string, env: ExecutableTrustEnv, trustedGid: number): Promise<void> {
  const dir = path.dirname(hostPath);
  for (const target of [dir, hostPath]) {
    const st = await env.lstat(target);
    const kind = st.mode & S_IFMT;
    if (kind === S_IFLNK || (st.uid !== env.uid && st.uid !== 0)) {
      throw new UnsafeExecutableError(`unsafe host executable metadata: ${target}`);
    }
    if (target === hostPath && (kind !== S_IFREG || (st.mode & 0o100) === 0)) {
      throw new UnsafeExecutableError(`host binary is not a user-executable regular file: ${hostPath}`);
    }
    if (target !== hostPath && kind !== S_IFDIR) {
      throw new UnsafeExecutableError(`host binary directory is not a directory: ${dir}`);
    }
    if (writableByOthers(st.mode, st.gid, trustedGid)) {
      throw new WritableExecutableError(hostPath);
    }
  }
}

/** Validates that `hostPath` and its parent/ancestor directories are trusted to exec. */
export async function validateExecutable(hostPath: string, env: ExecutableTrustEnv = realExecutableTrustEnv): Promise<void> {
  if (env.platform !== "linux" && env.platform !== "darwin") {
    throw new UnsafeExecutableError(`unsupported platform for host launch: ${env.platform}`);
  }
  const trustedGid = await env.trustedGroup();
  await validateAncestors(path.dirname(hostPath), env, trustedGid);
  await validateEntries(hostPath, env, trustedGid);
}
