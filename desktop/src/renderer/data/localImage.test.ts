import { Code, ConnectError } from "@connectrpc/connect";
import { describe, expect, it, vi } from "vitest";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import { createLocalImageReader, type LocalImageData, LocalImageError, loadLocalImage, localPathOf, type ObjectUrls, shortPath } from "./localImage";
import type { WorkspaceClient } from "./workspaceMappers";

const IMAGE: LocalImageData = { data: new Uint8Array([1, 2, 3]), mediaType: "image/png", width: 3, height: 2 };

function urls() {
  const made: string[] = [];
  const revoked: string[] = [];
  const api: ObjectUrls = {
    create: () => {
      const url = `blob:test/${made.length + 1}`;
      made.push(url);
      return url;
    },
    revoke: (url) => void revoked.push(url),
  };
  return { api, made, revoked };
}

const settle = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

describe("local image blob URL lifetime (FUG-156)", () => {
  it("shows the blob URL once the host answers and revokes it on dispose", async () => {
    const u = urls();
    const handle = loadLocalImage(() => Promise.resolve(IMAGE), u.api);
    expect(handle.state()).toEqual({ status: "loading" });
    await settle();
    expect(handle.state()).toEqual({ status: "ready", url: "blob:test/1", width: 3, height: 2 });
    expect(u.revoked).toEqual([]);
    handle.dispose();
    expect(u.revoked).toEqual(["blob:test/1"]);
    handle.dispose();
    expect(u.revoked).toEqual(["blob:test/1"]);
  });

  it("makes no URL when it is disposed before the bytes arrive", async () => {
    const u = urls();
    const read = deferred<LocalImageData>();
    const handle = loadLocalImage(() => read.promise, u.api);
    handle.dispose();
    read.resolve(IMAGE);
    await settle();
    expect(u.made).toEqual([]);
    expect(u.revoked).toEqual([]);
  });

  it("tells subscribers about each change and stops after unsubscribe", async () => {
    const u = urls();
    const listener = vi.fn();
    const handle = loadLocalImage(() => Promise.resolve(IMAGE), u.api);
    const stop = handle.subscribe(listener);
    await settle();
    expect(listener).toHaveBeenCalledTimes(1);
    stop();
    handle.dispose();
    expect(listener).toHaveBeenCalledTimes(1);
  });

  it("ends as refused with the host's reason, and makes no URL", async () => {
    const u = urls();
    const handle = loadLocalImage(() => Promise.reject(new LocalImageError("path_not_allowed")), u.api);
    await settle();
    expect(handle.state()).toEqual({ status: "refused", reason: "path_not_allowed" });
    expect(u.made).toEqual([]);
    handle.dispose();
    expect(u.revoked).toEqual([]);
  });

  it("treats an unexpected rejection as a failure without leaking its message", async () => {
    const handle = loadLocalImage(() => Promise.reject(new Error("/home/user/secret.png")), urls().api);
    await settle();
    expect(handle.state()).toEqual({ status: "refused", reason: "failed" });
  });
});

describe("local image reads through the host", () => {
  const refusal = (publicCode: string, code: Code) => new ConnectError("refused", code, undefined, [{ desc: ErrorDetailSchema, value: { code: publicCode } }]);
  const reader = (readLocalImage: unknown) => createLocalImageReader({ readLocalImage } as unknown as WorkspaceClient);

  it("sends the workspace, the root and the path, and returns the bytes", async () => {
    const readLocalImage = vi.fn().mockResolvedValue({ data: IMAGE.data, mediaType: "image/png", width: 3, height: 2 });
    await expect(reader(readLocalImage)("ws1", "main", "./out.png")).resolves.toEqual(IMAGE);
    expect(readLocalImage).toHaveBeenCalledWith({ workspaceId: "ws1", rootName: "main", path: "./out.png" });
  });

  it.each([
    ["image.path_not_allowed", Code.PermissionDenied, "path_not_allowed"],
    ["image.not_found", Code.NotFound, "not_found"],
    ["image.too_large", Code.ResourceExhausted, "too_large"],
    ["image.unsupported_type", Code.InvalidArgument, "unsupported_type"],
  ])("maps %s to a typed refusal", async (publicCode, code, reason) => {
    const read = reader(vi.fn().mockRejectedValue(refusal(publicCode, code)))("ws1", "main", "x.png");
    await expect(read).rejects.toMatchObject({ name: "LocalImageError", reason });
  });

  it("maps an unknown code and a transport failure to failed, without the host's text", async () => {
    const unknown = reader(vi.fn().mockRejectedValue(refusal("workspace.not_found", Code.NotFound)))("ws1", "main", "x.png");
    await expect(unknown).rejects.toMatchObject({ reason: "failed" });
    const down = reader(vi.fn().mockRejectedValue(new Error("socket /run/user/1000/fugue.sock closed")))("ws1", "main", "x.png");
    await expect(down).rejects.toSatisfy((e: LocalImageError) => e.reason === "failed" && !e.message.includes("socket"));
  });
});

describe("local image paths", () => {
  it("passes relative and absolute paths through and unwraps file: URLs", () => {
    expect(localPathOf("./out.png")).toBe("./out.png");
    expect(localPathOf("/tmp/shot.png")).toBe("/tmp/shot.png");
    expect(localPathOf("file:///tmp/my%20shot.png")).toBe("/tmp/my shot.png");
    expect(localPathOf("file://localhost/tmp/a.png")).toBe("/tmp/a.png");
  });

  it("does not ask the host about an empty path or a file: URL with a remote host", () => {
    expect(localPathOf("  ")).toBeNull();
    expect(localPathOf("file://example.test/share/a.png")).toBeNull();
    expect(localPathOf("file:///bad%zz.png")).toBeNull();
  });

  it("shortens to the last two segments", () => {
    expect(shortPath("out.png")).toBe("out.png");
    expect(shortPath("./out/chart.png")).toBe("out/chart.png");
    expect(shortPath("/home/user/Pictures/private/notes.png")).toBe("…/private/notes.png");
    expect(shortPath("/tmp/a.png")).toBe("…/tmp/a.png");
    expect(shortPath(`/x/${"y".repeat(80)}.png`)).toHaveLength(2 + 48);
  });
});
