import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { ENV_DATA_DIR, HostNotRunningError, readHostSocketPath, resolveDataDir } from "./socket";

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

describe("readHostSocketPath", () => {
  const dir = () => fs.mkdtempSync(path.join(os.tmpdir(), "hf-"));

  it("reads socket_path from host.json", async () => {
    const d = dir();
    fs.writeFileSync(path.join(d, "host.json"), JSON.stringify({ pid: 1, socket_path: "/run/fugue.sock" }));
    await expect(readHostSocketPath(d)).resolves.toBe("/run/fugue.sock");
  });
  it("reports a missing file as the host not running", async () => {
    await expect(readHostSocketPath(dir())).rejects.toBeInstanceOf(HostNotRunningError);
  });
  it("rejects a file without a socket path", async () => {
    const d = dir();
    fs.writeFileSync(path.join(d, "host.json"), "{}");
    await expect(readHostSocketPath(d)).rejects.toThrow(/socket_path/);
  });
  it("rejects a malformed file", async () => {
    const d = dir();
    fs.writeFileSync(path.join(d, "host.json"), "{");
    await expect(readHostSocketPath(d)).rejects.toThrow();
  });
});
