import { describe, expect, it, vi } from "vitest";
import { createFolderPickerHandler } from "./folderPicker";
import type { IpcInvokeEventLike } from "./windowManager";

const event: IpcInvokeEventLike = {};

describe("folder picker IPC (FUG-148)", () => {
  it("returns the directory the user picked, over the window that asked", async () => {
    const chooseDirectory = vi.fn(async () => ["/home/u/api"]);
    const handler = createFolderPickerHandler({ trustedWindow: () => ({ id: 7 }), chooseDirectory });
    expect(await handler(event)).toBe("/home/u/api");
    expect(chooseDirectory).toHaveBeenCalledWith(7);
  });

  it("returns null when the user cancels", async () => {
    const handler = createFolderPickerHandler({ trustedWindow: () => ({ id: 1 }), chooseDirectory: async () => [] });
    expect(await handler(event)).toBeNull();
  });

  it("returns null for an empty path", async () => {
    const handler = createFolderPickerHandler({ trustedWindow: () => ({ id: 1 }), chooseDirectory: async () => [""] });
    expect(await handler(event)).toBeNull();
  });

  it("never opens a dialog for a sender that is not the trusted app frame", async () => {
    const chooseDirectory = vi.fn(async () => ["/etc"]);
    const handler = createFolderPickerHandler({ trustedWindow: () => null, chooseDirectory });
    expect(await handler(event)).toBeNull();
    expect(chooseDirectory).not.toHaveBeenCalled();
  });

  it("takes the first path only", async () => {
    const handler = createFolderPickerHandler({ trustedWindow: () => ({ id: 1 }), chooseDirectory: async () => ["/a", "/b"] });
    expect(await handler(event)).toBe("/a");
  });
});
