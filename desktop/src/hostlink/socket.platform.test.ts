// Platform-dependent tests: they run against the real file system and real
// unix sockets, so they are the ones that must also pass on macOS (the
// `desktop (macos-latest)` job runs only `*.platform.test.ts`; Ubuntu runs
// everything). The fake-fs branches of the trust rules are in socket.test.ts.
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { FakeHost, shortTmpDir } from "../testing/fakeHost";
import { newLink, openWindow } from "../testing/harness";
import {
  dialHost,
  dialHostSocket,
  ENV_DATA_DIR,
  HostNotRunningError,
  readHostSocketPath,
  resolveDataDir,
  UntrustedHostError,
  type UntrustedReason,
} from "./socket";

async function reasonOf(p: Promise<unknown>): Promise<UntrustedReason | "ok"> {
  try {
    await p;
    return "ok";
  } catch (err) {
    if (err instanceof UntrustedHostError) return err.reason;
    throw err;
  }
}

describe("data directory on this platform", () => {
  it("defaults to the platform's config directory", () => {
    const expected =
      process.platform === "darwin"
        ? path.join(os.homedir(), "Library", "Application Support", "Fugue")
        : path.join(process.env.XDG_CONFIG_HOME ?? path.join(os.homedir(), ".config"), "Fugue");
    if (process.env.XDG_CONFIG_HOME !== undefined && !path.isAbsolute(process.env.XDG_CONFIG_HOME) && process.platform !== "darwin") return;
    expect(resolveDataDir({ ...process.env, [ENV_DATA_DIR]: undefined })).toBe(expected);
  });
});

describe(`trust against the real file system (${process.platform})`, () => {
  const root = fs.mkdtempSync(path.join(shortTmpDir(), "trust-"));
  const make = (name: string, dirMode: number) => {
    const d = path.join(root, name);
    fs.mkdirSync(d);
    fs.chmodSync(d, dirMode);
    return d;
  };
  const writeHost = (d: string, mode: number, socket = "/x") => {
    const f = path.join(d, "host.json");
    fs.writeFileSync(f, JSON.stringify({ socket_path: socket }), { mode });
    fs.chmodSync(f, mode);
    return f;
  };

  it("reads the discovery file of a private directory", async () => {
    const d = make("ok", 0o700);
    writeHost(d, 0o600, "/run/fugue.sock");
    await expect(readHostSocketPath(d)).resolves.toBe("/run/fugue.sock");
  });
  it("reports a missing file as the host not running", async () => {
    await expect(readHostSocketPath(make("empty", 0o700))).rejects.toBeInstanceOf(HostNotRunningError);
  });
  it("refuses a world-readable file and a group-readable directory", async () => {
    const d = make("loose-file", 0o700);
    writeHost(d, 0o644);
    expect(await reasonOf(readHostSocketPath(d))).toBe("not_private_file");
    const e = make("loose-dir", 0o750);
    writeHost(e, 0o600);
    expect(await reasonOf(readHostSocketPath(e))).toBe("not_private_directory");
  });
  it("refuses a symlinked host.json and a symlinked data dir", async () => {
    const d = make("link-file", 0o700);
    const real = writeHost(make("real", 0o700), 0o600);
    fs.symlinkSync(real, path.join(d, "host.json"));
    expect(await reasonOf(readHostSocketPath(d))).toBe("symlink");
    const target = make("target", 0o700);
    writeHost(target, 0o600);
    const link = path.join(root, "dirlink");
    fs.symlinkSync(target, link);
    expect(await reasonOf(readHostSocketPath(link))).toBe("symlink");
  });
  it("rejects a malformed file or one without a socket path", async () => {
    const d = make("bad", 0o700);
    fs.writeFileSync(path.join(d, "host.json"), "{}", { mode: 0o600 });
    await expect(readHostSocketPath(d)).rejects.toThrow(/socket_path/);
    fs.writeFileSync(path.join(d, "host.json"), "{", { mode: 0o600 });
    await expect(readHostSocketPath(d)).rejects.toThrow();
  });

  it("dials a trusted host socket and refuses loose ones before connecting", async () => {
    const d = make("sock", 0o700);
    const host = await FakeHost.start({ socketPath: path.join(d, "s") });
    try {
      fs.chmodSync(host.socketPath, 0o600);
      const conn = await dialHostSocket(host.socketPath);
      conn.destroy();
      fs.chmodSync(host.socketPath, 0o666);
      let connects = 0;
      const spy = () => {
        connects++;
        throw new Error("must not connect");
      };
      expect(await reasonOf(dialHostSocket(host.socketPath, undefined, spy))).toBe("not_private_socket");
      fs.chmodSync(host.socketPath, 0o600);
      fs.chmodSync(d, 0o770);
      expect(await reasonOf(dialHostSocket(host.socketPath, undefined, spy))).toBe("not_private_directory");
      expect(connects).toBe(0);
    } finally {
      await host.stop();
    }
  });
  it("refuses a symlink to a socket", async () => {
    const d = make("sock-link", 0o700);
    const host = await FakeHost.start({ socketPath: path.join(d, "s") });
    try {
      fs.chmodSync(host.socketPath, 0o600);
      fs.symlinkSync(host.socketPath, path.join(d, "alias"));
      expect(await reasonOf(dialHostSocket(path.join(d, "alias")))).toBe("symlink");
    } finally {
      await host.stop();
    }
  });
});

describe("hostlink against a fake host over a real unix socket", () => {
  it("fits sun_path (104 bytes on macOS) and talks through a trusted dial", async () => {
    const dir = fs.mkdtempSync(path.join(shortTmpDir(), "e2e-"));
    fs.chmodSync(dir, 0o700);
    const socketPath = path.join(dir, "s");
    expect(Buffer.byteLength(socketPath)).toBeLessThan(104);
    const host = await FakeHost.start({ socketPath });
    try {
      fs.chmodSync(socketPath, 0o600);
      fs.writeFileSync(path.join(dir, "host.json"), JSON.stringify({ pid: 1, socket_path: socketPath }), { mode: 0o600 });
      const env = { [ENV_DATA_DIR]: dir };
      const link = newLink(() => host, { dial: () => dialHost(env) });
      try {
        const w = openWindow(link, 1);
        await expect(w.client.unary("/fugue.host.v1.HostService/HostStatus", new Uint8Array(0))).resolves.toBeDefined();
        expect(host.hellos).toHaveLength(1);
      } finally {
        link.close();
      }
    } finally {
      await host.stop();
    }
  });
});
