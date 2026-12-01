import net from "node:net";
import { describe, expect, it } from "vitest";
import {
  checkSocketPath,
  dialHostSocket,
  ENV_DATA_DIR,
  HostNotRunningError,
  readHostSocketPath,
  resolveDataDir,
  type TrustEnv,
  type TrustStat,
  UntrustedHostError,
  type UntrustedReason,
} from "./socket";

describe("resolveDataDir (the Go client's DataDir rule)", () => {
  it("uses the absolute override", () => {
    expect(resolveDataDir({ [ENV_DATA_DIR]: "/data/fugue" }, "linux", "/home/u")).toBe("/data/fugue");
  });
  it("refuses a relative override", () => {
    expect(() => resolveDataDir({ [ENV_DATA_DIR]: "rel" }, "linux", "/home/u")).toThrow(/absolute/);
  });
  it("defaults to <config dir>/Fugue on Linux", () => {
    expect(resolveDataDir({}, "linux", "/home/u")).toBe("/home/u/.config/Fugue");
    expect(resolveDataDir({ XDG_CONFIG_HOME: "/xdg" }, "linux", "/home/u")).toBe("/xdg/Fugue");
    expect(resolveDataDir({ XDG_CONFIG_HOME: "relative" }, "linux", "/home/u")).toBe("/home/u/.config/Fugue");
  });
  it("defaults to Application Support on macOS", () => {
    expect(resolveDataDir({}, "darwin", "/Users/u")).toBe("/Users/u/Library/Application Support/Fugue");
  });
});

const S_DIR = 0o040000;
const S_REG = 0o100000;
const S_SOCK = 0o140000;
const S_LNK = 0o120000;
const ME = 1000;

const st = (kind: number, perm: number, uid = ME, ino = 1): TrustStat => ({ uid, mode: kind | perm, dev: 1, ino, size: 10 });

/** A fake file system of path -> stat (lstat view) and path -> content; used to run both platform branches without a real owner. */
function fakeEnv(platform: NodeJS.Platform, files: Record<string, TrustStat>, content: Record<string, string> = {}): TrustEnv {
  const enoent = () => Object.assign(new Error("ENOENT"), { code: "ENOENT" });
  const get = (p: string) =>
    files[p] ??
    (() => {
      throw enoent();
    })();
  return {
    platform,
    uid: ME,
    stat: async (p) => get(p),
    lstat: async (p) => get(p),
    readNoFollow: async (p, directory) => {
      const found = get(p);
      if ((found.mode & 0o170000) === S_LNK) throw Object.assign(new Error("ELOOP"), { code: "ELOOP" });
      return { stat: found, text: directory ? "" : (content[p] ?? "") };
    },
  };
}

async function reasonOf(p: Promise<unknown>): Promise<UntrustedReason | "ok"> {
  try {
    await p;
    return "ok";
  } catch (err) {
    if (err instanceof UntrustedHostError) return err.reason;
    throw err;
  }
}

describe.each(["linux", "darwin"] as const)("discovery trust on %s (ReadTrustedHostFile)", (platform) => {
  const file = "/d/host.json";
  const good = { "/d": st(S_DIR, 0o700), [file]: st(S_REG, 0o600) };
  const body = { [file]: JSON.stringify({ socket_path: "/d/s" }) };

  it("accepts a private directory and file", async () => {
    await expect(readHostSocketPath("/d", fakeEnv(platform, good, body))).resolves.toBe("/d/s");
  });
  it.each([
    ["a directory of another user", { "/d": st(S_DIR, 0o700, 0), [file]: good[file] }, "not_private_directory"],
    ["a group-readable directory", { "/d": st(S_DIR, 0o750), [file]: good[file] }, "not_private_directory"],
    ["a world-writable directory", { "/d": st(S_DIR, 0o777), [file]: good[file] }, "not_private_directory"],
    ["a data dir that is a symlink", { "/d": st(S_LNK, 0o777), [file]: good[file] }, "symlink"],
    ["a file of another user", { "/d": good["/d"], [file]: st(S_REG, 0o600, 0) }, "not_private_file"],
    ["a group-writable file", { "/d": good["/d"], [file]: st(S_REG, 0o660) }, "not_private_file"],
    ["a world-readable file", { "/d": good["/d"], [file]: st(S_REG, 0o644) }, "not_private_file"],
    ["a host.json that is a symlink", { "/d": good["/d"], [file]: st(S_LNK, 0o777) }, "symlink"],
    ["a host.json that is not a regular file", { "/d": good["/d"], [file]: st(S_SOCK, 0o600) }, "not_private_file"],
  ] as const)("refuses %s", async (_name, files, reason) => {
    expect(await reasonOf(readHostSocketPath("/d", fakeEnv(platform, files, body)))).toBe(reason);
  });
  it("reports a missing directory or file as the host not running", async () => {
    await expect(readHostSocketPath("/d", fakeEnv(platform, {}))).rejects.toBeInstanceOf(HostNotRunningError);
    await expect(readHostSocketPath("/d", fakeEnv(platform, { "/d": good["/d"] }))).rejects.toBeInstanceOf(HostNotRunningError);
  });
  it("refuses an oversized file", async () => {
    const big = { [file]: `{"socket_path":"/d/s","x":"${"a".repeat(70_000)}"}` };
    expect(await reasonOf(readHostSocketPath("/d", fakeEnv(platform, good, big)))).toBe("too_large");
  });
});

describe.each(["linux", "darwin"] as const)("socket trust on %s (DialTrusted)", (platform) => {
  const sock = "/d/s";
  const good = { "/d": st(S_DIR, 0o700), [sock]: st(S_SOCK, 0o600) };

  it("accepts a private socket in a private directory", async () => {
    await expect(checkSocketPath(sock, fakeEnv(platform, good))).resolves.toMatchObject({ ino: 1 });
  });
  it.each([
    ["a directory of another user", { "/d": st(S_DIR, 0o700, 0), [sock]: good[sock] }, "not_private_directory"],
    ["a group-writable directory", { "/d": st(S_DIR, 0o770), [sock]: good[sock] }, "not_private_directory"],
    ["a socket of another user", { "/d": good["/d"], [sock]: st(S_SOCK, 0o600, 0) }, "not_private_socket"],
    ["a group-accessible socket", { "/d": good["/d"], [sock]: st(S_SOCK, 0o660) }, "not_private_socket"],
    ["a world-writable socket", { "/d": good["/d"], [sock]: st(S_SOCK, 0o666) }, "not_private_socket"],
    ["a symlink in place of the socket", { "/d": good["/d"], [sock]: st(S_LNK, 0o777) }, "symlink"],
    ["a regular file in place of the socket", { "/d": good["/d"], [sock]: st(S_REG, 0o600) }, "not_private_socket"],
  ] as const)("refuses %s", async (_name, files, reason) => {
    expect(await reasonOf(checkSocketPath(sock, fakeEnv(platform, files)))).toBe(reason);
  });
  it("refuses a relative socket path", async () => {
    expect(await reasonOf(checkSocketPath("s", fakeEnv(platform, good)))).toBe("not_private_socket");
  });
  it("reports a missing socket as HostNotRunningError", async () => {
    await expect(checkSocketPath("/d/missing", fakeEnv(platform, { "/d": good["/d"] }))).rejects.toBeInstanceOf(HostNotRunningError);
  });
});

describe("unsupported platforms", () => {
  it("refuses win32 for discovery and socket", async () => {
    const env = fakeEnv("win32", {});
    expect(await reasonOf(readHostSocketPath("/d", env))).toBe("unsupported_platform");
    expect(await reasonOf(checkSocketPath("/d/s", env))).toBe("unsupported_platform");
  });
});

describe("dial after the check", () => {
  it("refuses when the socket path changed identity while connecting", async () => {
    const files: Record<string, TrustStat> = { "/d": st(S_DIR, 0o700), "/d/s": st(S_SOCK, 0o600, ME, 1) };
    const env = fakeEnv("linux", files);
    const swapping: TrustEnv = {
      ...env,
      lstat: async (p) => {
        const result = await env.lstat(p);
        files["/d/s"] = st(S_SOCK, 0o600, ME, 2); // a different socket from now on
        return result;
      },
    };
    const connect = () => {
      const s = new net.Socket();
      queueMicrotask(() => s.emit("connect"));
      return s;
    };
    expect(await reasonOf(dialHostSocket("/d/s", swapping, connect))).toBe("swapped");
  });

  it("maps ECONNREFUSED on a stale socket to HostNotRunningError", async () => {
    const files: Record<string, TrustStat> = { "/d": st(S_DIR, 0o700), "/d/s": st(S_SOCK, 0o600, ME, 1) };
    const env = fakeEnv("linux", files);
    const connect = () => {
      const s = new net.Socket();
      queueMicrotask(() => s.emit("error", Object.assign(new Error("connect ECONNREFUSED"), { code: "ECONNREFUSED" })));
      return s;
    };
    await expect(dialHostSocket("/d/s", env, connect)).rejects.toBeInstanceOf(HostNotRunningError);
  });
});
