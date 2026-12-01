// Finding and dialing the host socket, the way the Go client does it
// (pkg/client DataDir, ReadHostFile): the data directory is
// $SYNX_FUGUE_DATA_DIR when set (it must be absolute), else <user config
// dir>/Fugue; the socket path is the `socket_path` of <data dir>/host.json.
//
// Both the discovery file and the socket are read under the trust rules of
// the Go client (client.ReadTrustedHostFile and client.DialTrusted, ES-05):
// a private directory and file owned by the current user, no symlinks, and a
// socket owned by the user that nobody else can reach. A failed check is an
// UntrustedHostError and happens before a single byte is sent.
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";

export const ENV_DATA_DIR = "SYNX_FUGUE_DATA_DIR";
const DATA_DIR_NAME = "Fugue";
const HOST_FILE_NAME = "host.json";
const MAX_HOST_FILE_BYTES = 64 * 1024;

/** No host has written discovery here: it is not running, or still starting. */
export class HostNotRunningError extends Error {
  override readonly name = "HostNotRunningError";
}

/** Host discovery or the host socket failed a trust check; nothing was sent. */
export class UntrustedHostError extends Error {
  override readonly name = "UntrustedHostError";
  constructor(
    readonly reason: UntrustedReason,
    detail: string,
  ) {
    super(`untrusted host (${reason}): ${detail}`);
  }
}

export type UntrustedReason =
  | "unsupported_platform"
  | "not_private_directory" // not a directory, not owned by the user, or group/other can access it
  | "not_private_file" // host.json is not a regular file owned by the user with no group/other access
  | "not_private_socket" // not a socket owned by the user with no group/other access
  | "symlink" // a link where a real file or directory is required
  | "too_large"
  | "swapped"; // the socket path changed identity while dialing

/** The part of a stat result the trust rules read. */
export interface TrustStat {
  readonly uid: number;
  readonly mode: number;
  readonly dev: number;
  readonly ino: number;
  readonly size: number;
}

const S_IFMT = 0o170000;
const S_IFDIR = 0o040000;
const S_IFREG = 0o100000;
const S_IFSOCK = 0o140000;
const S_IFLNK = 0o120000;
const GROUP_OTHER = 0o077;

/** The file system and user the checks run against; tests inject a fake. */
export interface TrustEnv {
  readonly platform: NodeJS.Platform;
  readonly uid: number;
  /** stat following symlinks. */
  stat(p: string): Promise<TrustStat>;
  /** stat of the link itself. */
  lstat(p: string): Promise<TrustStat>;
  /** Opens a path read-only, refusing a symlink as the last component; returns the stat of the opened object and its content. */
  readNoFollow(p: string, directory: boolean, maxBytes: number): Promise<{ stat: TrustStat; text: string }>;
}

function toTrustStat(st: fs.Stats | fs.BigIntStats): TrustStat {
  return { uid: Number(st.uid), mode: Number(st.mode), dev: Number(st.dev), ino: Number(st.ino), size: Number(st.size) };
}

export const realTrustEnv: TrustEnv = {
  platform: process.platform,
  uid: typeof process.getuid === "function" ? process.getuid() : -1,
  async stat(p) {
    return toTrustStat(await fs.promises.stat(p));
  },
  async lstat(p) {
    return toTrustStat(await fs.promises.lstat(p));
  },
  async readNoFollow(p, directory, maxBytes) {
    const c = fs.constants;
    const flags = c.O_RDONLY | c.O_NOFOLLOW | c.O_NONBLOCK | (directory ? c.O_DIRECTORY : 0);
    const handle = await fs.promises.open(p, flags);
    try {
      const stat = toTrustStat(await handle.stat());
      if (directory) return { stat, text: "" };
      if ((stat.mode & S_IFMT) !== S_IFREG) return { stat, text: "" };
      const buf = Buffer.alloc(maxBytes + 1);
      const { bytesRead } = await handle.read(buf, 0, buf.length, 0);
      return { stat, text: buf.subarray(0, bytesRead).toString("utf8") };
    } finally {
      await handle.close();
    }
  },
};

function code(err: unknown): string | undefined {
  return (err as NodeJS.ErrnoException | null)?.code;
}

function requireSupported(env: TrustEnv): void {
  // The Go client supports the same two platforms (socket_trust_unix.go).
  if (env.platform !== "linux" && env.platform !== "darwin") throw new UntrustedHostError("unsupported_platform", env.platform);
}

function checkPrivateDir(st: TrustStat, env: TrustEnv, what: string): void {
  if ((st.mode & S_IFMT) !== S_IFDIR || st.uid !== env.uid || (st.mode & GROUP_OTHER) !== 0) {
    throw new UntrustedHostError("not_private_directory", `${what} must be a directory owned by the current user with no group or other access`);
  }
}

/** The data directory a client looks for host.json in. */
export function resolveDataDir(
  env: Readonly<Record<string, string | undefined>> = process.env,
  platform: NodeJS.Platform = process.platform,
  home: string = os.homedir(),
): string {
  const override = env[ENV_DATA_DIR];
  if (override !== undefined) {
    if (!path.isAbsolute(override)) throw new Error(`${ENV_DATA_DIR} must be an absolute path`);
    return path.normalize(override);
  }
  // os.UserConfigDir of the Go standard library.
  let base: string;
  if (platform === "darwin") {
    base = path.join(home, "Library", "Application Support");
  } else {
    const xdg = env.XDG_CONFIG_HOME;
    base = xdg !== undefined && path.isAbsolute(xdg) ? xdg : path.join(home, ".config");
  }
  return path.join(base, DATA_DIR_NAME);
}

/**
 * Reads the socket path from <dataDir>/host.json under the rules of
 * client.ReadTrustedHostFile: dataDir is a real directory (not a symlink)
 * owned by the user with no group/other access, and host.json is a regular
 * file, not a symlink, owned by the user with no group/other access.
 */
export async function readHostSocketPath(dataDir: string, env: TrustEnv = realTrustEnv): Promise<string> {
  requireSupported(env);
  const file = path.join(dataDir, HOST_FILE_NAME);
  // The directory is opened without following a final symlink and judged by
  // the opened object, so what is checked is what is used.
  try {
    const dir = await env.readNoFollow(dataDir, true, 0);
    checkPrivateDir(dir.stat, env, dataDir);
  } catch (err) {
    if (err instanceof UntrustedHostError) throw err;
    if (code(err) === "ENOENT") throw new HostNotRunningError(`no ${HOST_FILE_NAME} in ${dataDir}`);
    // O_DIRECTORY|O_NOFOLLOW reports a symlink as ELOOP or ENOTDIR, by platform.
    if (code(err) === "ELOOP" || code(err) === "ENOTDIR") {
      const linked = await env.lstat(dataDir).then(
        (l) => (l.mode & S_IFMT) === S_IFLNK,
        () => false,
      );
      throw new UntrustedHostError(linked ? "symlink" : "not_private_directory", `${dataDir} is a ${linked ? "symlink" : "not a directory"}`);
    }
    throw err;
  }
  let opened: { stat: TrustStat; text: string };
  try {
    opened = await env.readNoFollow(file, false, MAX_HOST_FILE_BYTES);
  } catch (err) {
    if (code(err) === "ENOENT") throw new HostNotRunningError(`no ${HOST_FILE_NAME} in ${dataDir}`);
    if (code(err) === "ELOOP") throw new UntrustedHostError("symlink", `${file} is a symlink`);
    throw err;
  }
  const { stat, text } = opened;
  if ((stat.mode & S_IFMT) !== S_IFREG || stat.uid !== env.uid || (stat.mode & GROUP_OTHER) !== 0) {
    throw new UntrustedHostError("not_private_file", `${file} must be a regular file owned by the current user with no group or other access`);
  }
  if (Buffer.byteLength(text) > MAX_HOST_FILE_BYTES) throw new UntrustedHostError("too_large", `${file} is too large`);
  const parsed: unknown = JSON.parse(text);
  const socket = typeof parsed === "object" && parsed !== null ? (parsed as { socket_path?: unknown }).socket_path : undefined;
  if (typeof socket !== "string" || socket === "") throw new Error(`${file} has no socket_path`);
  return socket;
}

/**
 * The checks of client.validateSocket, run before the dial: the socket's
 * directory is private and the user's, and the socket itself (not a symlink)
 * is a socket owned by the user with no group/other access. Returns the
 * socket's identity for the check after the dial.
 */
export async function checkSocketPath(socketPath: string, env: TrustEnv = realTrustEnv): Promise<TrustStat> {
  requireSupported(env);
  if (!path.isAbsolute(socketPath)) throw new UntrustedHostError("not_private_socket", "socket path must be absolute");
  const dir = path.dirname(socketPath);
  let dirStat: TrustStat;
  try {
    dirStat = await env.stat(dir);
  } catch (err) {
    if (code(err) === "ENOENT") throw new HostNotRunningError(`socket directory ${dir} is missing`);
    throw err;
  }
  checkPrivateDir(dirStat, env, dir);
  let st: TrustStat;
  try {
    st = await env.lstat(socketPath);
  } catch (err) {
    if (code(err) === "ENOENT") throw new HostNotRunningError(`socket ${socketPath} is missing`);
    throw err;
  }
  if ((st.mode & S_IFMT) === S_IFLNK) throw new UntrustedHostError("symlink", `${socketPath} is a symlink`);
  if ((st.mode & S_IFMT) !== S_IFSOCK || st.uid !== env.uid || (st.mode & GROUP_OTHER) !== 0) {
    throw new UntrustedHostError("not_private_socket", `${socketPath} must be a socket owned by the current user with no group or other access`);
  }
  return st;
}

/**
 * Opens the connection to the host socket after the trust checks, the
 * equivalent of client.DialTrusted. The caller sends nothing until this
 * resolves.
 *
 * Peer uid (ES-05): Node has no SO_PEERCRED or LOCAL_PEERCRED and the hostlink
 * may not carry a native module (desktop-shell section 6), so the peer's uid
 * is not read. What stands in for it: the socket is in a directory only the
 * user (and root) can write to and is owned by the user, so no other uid can
 * have bound that path; after the dial the path must still be the same
 * socket (dev and inode), so a swap during the connect is caught. The gap
 * that remains is a listener of another uid that is not the path's owner,
 * which needs write access to the private directory. Closing it fully needs a
 * host-side check the client can read; that is an open design question.
 */
export async function dialHostSocket(socketPath: string, env: TrustEnv = realTrustEnv, connect: (p: string) => net.Socket = net.connect): Promise<net.Socket> {
  const before = await checkSocketPath(socketPath, env);
  const socket = connect(socketPath);
  try {
    await new Promise<void>((resolve, reject) => {
      const onError = (err: unknown) => {
        const c = code(err);
        if (c === "ENOENT" || c === "ECONNREFUSED") {
          reject(new HostNotRunningError(`host socket ${socketPath} is unreachable (${c})`));
          return;
        }
        reject(err);
      };
      socket.once("error", onError);
      socket.once("connect", () => {
        socket.removeListener("error", onError);
        resolve();
      });
    });
    const after = await env.lstat(socketPath);
    if (after.dev !== before.dev || after.ino !== before.ino || after.uid !== before.uid) {
      throw new UntrustedHostError("swapped", `${socketPath} changed while connecting`);
    }
  } catch (err) {
    socket.destroy();
    throw err;
  }
  return socket;
}

/** Finds the socket the way the Go client does and dials it. */
export async function dialHost(env: Readonly<Record<string, string | undefined>> = process.env): Promise<net.Socket> {
  return dialHostSocket(await readHostSocketPath(resolveDataDir(env)));
}

/** Probes whether a trusted host is currently listening in dataDir without sending bytes. */
export async function probeHost(dataDir: string, env: TrustEnv = realTrustEnv, connect: (p: string) => net.Socket = net.connect): Promise<void> {
  const socketPath = await readHostSocketPath(dataDir, env);
  const socket = await dialHostSocket(socketPath, env, connect);
  socket.destroy();
}
