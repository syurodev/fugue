import { describe, expect, it, vi } from "vitest";
import { createMemoryFilesHandlers, type MemoryFilesDeps, safeMarkdownName } from "./memoryFiles";
import type { IpcInvokeEventLike } from "./windowManager";

const event: IpcInvokeEventLike = {};

function deps(over: Partial<MemoryFilesDeps> = {}): MemoryFilesDeps {
  return {
    trustedWindow: () => ({ id: 3 }),
    chooseSavePath: async () => "/home/u/out/mem.md",
    chooseOpenPath: async () => "/home/u/in/mem.md",
    writeFile: async () => undefined,
    fileSize: async () => 10,
    readFile: async () => new Uint8Array([104, 105]),
    ...over,
  };
}

describe("memory file dialogs (FUG-210)", () => {
  it("writes the bytes to the path the user chose and returns only the file name", async () => {
    const writeFile = vi.fn(async () => undefined);
    const chooseSavePath = vi.fn(async () => "/home/u/out/mem.md");
    const handlers = createMemoryFilesHandlers(deps({ writeFile, chooseSavePath }));
    const bytes = new Uint8Array([1, 2]);
    expect(await handlers.save(event, bytes, "workspace.md")).toBe("mem.md");
    expect(writeFile).toHaveBeenCalledWith("/home/u/out/mem.md", bytes);
    expect(chooseSavePath).toHaveBeenCalledWith(3, "workspace.md");
  });

  it("writes nothing when the user cancels the save dialog", async () => {
    const writeFile = vi.fn(async () => undefined);
    const handlers = createMemoryFilesHandlers(deps({ chooseSavePath: async () => null, writeFile }));
    expect(await handlers.save(event, new Uint8Array(1), "a.md")).toBeNull();
    expect(writeFile).not.toHaveBeenCalled();
  });

  it("answers an untrusted sender like a cancel and opens no dialog", async () => {
    const chooseSavePath = vi.fn(async () => "/etc/passwd");
    const chooseOpenPath = vi.fn(async () => "/etc/passwd");
    const handlers = createMemoryFilesHandlers(deps({ trustedWindow: () => null, chooseSavePath, chooseOpenPath }));
    expect(await handlers.save(event, new Uint8Array(1), "a.md")).toBeNull();
    expect(await handlers.open(event)).toBeNull();
    expect(chooseSavePath).not.toHaveBeenCalled();
    expect(chooseOpenPath).not.toHaveBeenCalled();
  });

  it("rejects content that is not a byte array", async () => {
    const handlers = createMemoryFilesHandlers(deps());
    await expect(handlers.save(event, "text", "a.md")).rejects.toThrow();
  });

  it("reads the chosen file", async () => {
    const handlers = createMemoryFilesHandlers(deps());
    expect(await handlers.open(event)).toEqual({ name: "mem.md", content: new Uint8Array([104, 105]) });
  });

  it("returns null on cancel and refuses a file over 32 MiB without reading it", async () => {
    const readFile = vi.fn(async () => new Uint8Array(0));
    expect(await createMemoryFilesHandlers(deps({ chooseOpenPath: async () => null })).open(event)).toBeNull();
    const big = createMemoryFilesHandlers(deps({ fileSize: async () => 32 * 1024 * 1024 + 1, readFile }));
    await expect(big.open(event)).rejects.toThrow();
    expect(readFile).not.toHaveBeenCalled();
  });

  it("keeps the suggested name a bare .md file name", () => {
    expect(safeMarkdownName("../../etc/passwd")).toBe("passwd.md");
    expect(safeMarkdownName("notes")).toBe("notes.md");
    expect(safeMarkdownName("C:\\x\\mem.MD")).toBe("mem.MD");
    expect(safeMarkdownName("")).toBe("fugue-memory.md");
    expect(safeMarkdownName(42)).toBe("fugue-memory.md");
  });
});
