// Finding and dialing the host socket, the way the Go client does it
// (pkg/client DataDir, ReadHostFile): the data directory is
// $SYNX_FUGUE_DATA_DIR when set (it must be absolute), else <user config
// dir>/Fugue; the socket path is the `socket_path` of <data dir>/host.json.
import { readFile } from "node:fs/promises";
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

/** Reads the socket path from <dataDir>/host.json. */
export async function readHostSocketPath(dataDir: string): Promise<string> {
  const file = path.join(dataDir, HOST_FILE_NAME);
  let text: string;
  try {
    // TODO(FUG-137): read through the trusted-discovery rules of
    // client.ReadTrustedHostFile (private directory, owner, mode) instead.
    text = await readFile(file, "utf8");
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code === "ENOENT") throw new HostNotRunningError(`no ${HOST_FILE_NAME} in ${dataDir}`);
    throw err;
  }
  if (text.length > MAX_HOST_FILE_BYTES) throw new Error(`${file} is too large`);
  const parsed: unknown = JSON.parse(text);
  const socket = typeof parsed === "object" && parsed !== null ? (parsed as { socket_path?: unknown }).socket_path : undefined;
  if (typeof socket !== "string" || socket === "") throw new Error(`${file} has no socket_path`);
  return socket;
}

/**
 * Opens the connection to the host socket.
 *
 * TODO(FUG-137): this is the plain dial, equal to client.Dial. ES-05 requires
 * the trusted dial of client.DialTrusted before any byte is sent: the socket
 * directory is private and owned by the user, the socket has the right owner
 * and mode, and the peer's uid is the user's. Until FUG-137 lands the hostlink
 * trusts whatever listens on the path. Do not widen what this function
 * accepts; replace it.
 */
export function dialHostSocket(socketPath: string): net.Socket {
  return net.connect(socketPath);
}

/** Finds the socket the way the Go client does and dials it. */
export async function dialHost(env: Readonly<Record<string, string | undefined>> = process.env): Promise<net.Socket> {
  return dialHostSocket(await readHostSocketPath(resolveDataDir(env)));
}
