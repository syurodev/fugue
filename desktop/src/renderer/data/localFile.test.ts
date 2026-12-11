import { Code, ConnectError } from "@connectrpc/connect";
import { describe, expect, it, vi } from "vitest";
import { ErrorDetailSchema } from "../../gen/fugue/host/v1/error_detail_pb";
import { createLocalFileReader, forgetFileMissing, isFileMissing, markFileMissing, subscribeFileMissing } from "./localFile";
import type { WorkspaceClient } from "./workspaceMappers";

const refusal = (publicCode: string, code: Code) => new ConnectError("refused", code, undefined, [{ desc: ErrorDetailSchema, value: { code: publicCode } }]);
const reader = (readLocalFile: unknown) => createLocalFileReader({ readLocalFile } as unknown as WorkspaceClient);

const answer = {
  kind: "text",
  content: "a\nb",
  totalLines: 2n,
  language: "go",
  truncated: false,
  sizeBytes: 3n,
  resolvedPath: "/ws/a.go",
  rootRelativePath: "a.go",
};

describe("local file reads through the host (FUG-261)", () => {
  it("sends the workspace, root, path and range, and maps the answer", async () => {
    const readLocalFile = vi.fn().mockResolvedValue(answer);
    await expect(reader(readLocalFile)("ws1", "main", "a.go", { start: 3, end: 9 })).resolves.toEqual({
      kind: "text",
      content: "a\nb",
      totalLines: 2,
      language: "go",
      truncated: false,
      sizeBytes: 3,
      resolvedPath: "/ws/a.go",
      rootRelativePath: "a.go",
    });
    expect(readLocalFile).toHaveBeenCalledWith({ workspaceId: "ws1", rootName: "main", path: "a.go", startLine: 3n, endLine: 9n });
  });

  it("asks for the whole file when no range is given", async () => {
    const readLocalFile = vi.fn().mockResolvedValue(answer);
    await reader(readLocalFile)("ws1", "main", "a.go");
    expect(readLocalFile).toHaveBeenCalledWith({ workspaceId: "ws1", rootName: "main", path: "a.go", startLine: 0n, endLine: 0n });
  });

  it.each([
    ["workspace.file_not_found", Code.NotFound, "not_found"],
    ["workspace.path_outside_root", Code.PermissionDenied, "denied"],
    ["workspace.path_denied", Code.PermissionDenied, "denied"],
    ["workspace.not_found", Code.NotFound, "failed"],
  ])("maps %s to %s", async (publicCode, code, reason) => {
    await expect(reader(vi.fn().mockRejectedValue(refusal(publicCode, code)))("ws1", "main", "x")).rejects.toMatchObject({ name: "LocalFileError", reason });
  });

  it("answers failed, without the host's text, for a transport failure or a kind it does not know", async () => {
    const down = reader(vi.fn().mockRejectedValue(new Error("socket /run/user/1000/fugue.sock closed")))("ws1", "main", "/home/u/secret.txt");
    await expect(down).rejects.toSatisfy((e: Error) => e.name === "LocalFileError" && !e.message.includes("socket") && !e.message.includes("secret"));
    const odd = reader(vi.fn().mockResolvedValue({ ...answer, kind: "image" }))("ws1", "main", "x");
    await expect(odd).rejects.toMatchObject({ reason: "failed" });
  });
});

describe("the missing-file cache", () => {
  it("holds a missing reference until its time is up and tells the listeners", () => {
    const heard = vi.fn();
    const stop = subscribeFileMissing(heard);
    markFileMissing("k1", 1000);
    expect(heard).toHaveBeenCalledTimes(1);
    expect(isFileMissing("k1", 1000 + 29_999)).toBe(true);
    expect(isFileMissing("k1", 1000 + 30_000)).toBe(false);
    markFileMissing("k2", 0);
    forgetFileMissing("k2");
    expect(isFileMissing("k2", 1)).toBe(false);
    stop();
    markFileMissing("k3", 0);
    expect(heard).toHaveBeenCalledTimes(3);
    forgetFileMissing("k3");
  });
});
