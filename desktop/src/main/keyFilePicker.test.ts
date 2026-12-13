import { describe, expect, it, vi } from "vitest";
import { KEY_FILE_PATH_MAX_BYTES } from "../shared/allowlist";
import { createKeyFilePickerHandler } from "./keyFilePicker";
import type { IpcInvokeEventLike } from "./windowManager";

const event: IpcInvokeEventLike = {};

describe("key file picker IPC (FUG-287)", () => {
  it("returns the path the user picked, over the window that asked", async () => {
    const chooseFile = vi.fn(async () => ["/home/u/.ssh/id_ed25519"]);
    const handler = createKeyFilePickerHandler({ trustedWindow: () => ({ id: 7 }), chooseFile });
    expect(await handler(event)).toBe("/home/u/.ssh/id_ed25519");
    expect(chooseFile).toHaveBeenCalledWith(7, "ssh");
  });

  it("starts where a fixed kind says, and treats a path or anything else from the renderer as the SSH default", async () => {
    const chooseFile = vi.fn(async (_window: number, _start: string) => ["/home/u/ca.pem"]);
    const handler = createKeyFilePickerHandler({ trustedWindow: () => ({ id: 3 }), chooseFile });
    await handler(event, "home");
    await handler(event, "ssh");
    await handler(event, "/etc");
    await handler(event, { path: "/etc" });
    await handler(event);
    expect(chooseFile.mock.calls.map((c) => c[1])).toEqual(["home", "ssh", "ssh", "ssh", "ssh"]);
  });

  it("returns null when the user cancels or the path is empty", async () => {
    expect(await createKeyFilePickerHandler({ trustedWindow: () => ({ id: 1 }), chooseFile: async () => [] })(event)).toBeNull();
    expect(await createKeyFilePickerHandler({ trustedWindow: () => ({ id: 1 }), chooseFile: async () => [""] })(event)).toBeNull();
  });

  it("never opens a dialog for a sender that is not the trusted app frame", async () => {
    const chooseFile = vi.fn(async () => ["/etc/shadow"]);
    expect(await createKeyFilePickerHandler({ trustedWindow: () => null, chooseFile })(event)).toBeNull();
    expect(chooseFile).not.toHaveBeenCalled();
  });

  it("refuses a path over the byte cap, counted in bytes", async () => {
    const atCap = `/${"a".repeat(KEY_FILE_PATH_MAX_BYTES - 1)}`;
    const over = `/${"é".repeat(KEY_FILE_PATH_MAX_BYTES / 2)}`;
    expect(await createKeyFilePickerHandler({ trustedWindow: () => ({ id: 1 }), chooseFile: async () => [atCap] })(event)).toBe(atCap);
    expect(await createKeyFilePickerHandler({ trustedWindow: () => ({ id: 1 }), chooseFile: async () => [over] })(event)).toBeNull();
  });
});
