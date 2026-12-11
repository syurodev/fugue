import { describe, expect, it, vi } from "vitest";
import { createLocalFileActionHandlers, isRunnable, type LocalFileActionDeps, type LocalFileStat } from "./localFileActions";
import type { IpcInvokeEventLike } from "./windowManager";

const event: IpcInvokeEventLike = {};
const file = (mode = 0o644): LocalFileStat => ({ isFile: () => true, isDirectory: () => false, mode });
const dir: LocalFileStat = { isFile: () => false, isDirectory: () => true, mode: 0o755 };
const other: LocalFileStat = { isFile: () => false, isDirectory: () => false, mode: 0o644 };

function deps(over: Partial<LocalFileActionDeps> = {}): LocalFileActionDeps {
  return {
    trustedWindow: () => ({ id: 1 }),
    realpath: async (p) => p,
    stat: async () => file(),
    canRead: async () => undefined,
    openPath: vi.fn(async () => ""),
    showItemInFolder: vi.fn(),
    platform: "linux",
    ...over,
  };
}

describe("local file actions (FUG-261)", () => {
  it("opens a readable regular file with the default app", async () => {
    const d = deps();
    expect(await createLocalFileActionHandlers(d).open(event, "/home/u/repo/main.go")).toBe("opened");
    expect(d.openPath).toHaveBeenCalledWith("/home/u/repo/main.go");
  });

  it("acts on the path with symlinks resolved, not the one it was given", async () => {
    const d = deps({ realpath: async () => "/real/target.txt" });
    await createLocalFileActionHandlers(d).reveal(event, "/home/u/link.txt");
    expect(d.showItemInFolder).toHaveBeenCalledWith("/real/target.txt");
  });

  it("reveals a file and a folder", async () => {
    const d = deps({ stat: async () => dir });
    expect(await createLocalFileActionHandlers(d).reveal(event, "/home/u/repo")).toBe("revealed");
    expect(d.showItemInFolder).toHaveBeenCalledWith("/home/u/repo");
  });

  it("refuses an untrusted sender without touching the disk", async () => {
    const realpath = vi.fn(async (p: string) => p);
    const d = deps({ trustedWindow: () => null, realpath });
    const handlers = createLocalFileActionHandlers(d);
    expect(await handlers.open(event, "/a/b")).toBe("refused");
    expect(await handlers.reveal(event, "/a/b")).toBe("refused");
    expect(realpath).not.toHaveBeenCalled();
    expect(d.openPath).not.toHaveBeenCalled();
    expect(d.showItemInFolder).not.toHaveBeenCalled();
  });

  it.each([
    ["not a string", 42],
    ["empty", ""],
    ["relative", "src/main.go"],
    ["a NUL byte", "/a/b\0c"],
    ["too long", `/${"a".repeat(5000)}`],
    ["a URL", "https://example.com/a"],
  ])("refuses a path that is %s", async (_name, value) => {
    const d = deps();
    const handlers = createLocalFileActionHandlers(d);
    expect(await handlers.open(event, value)).toBe("refused");
    expect(await handlers.reveal(event, value)).toBe("refused");
    expect(d.openPath).not.toHaveBeenCalled();
    expect(d.showItemInFolder).not.toHaveBeenCalled();
  });

  it("refuses a missing path, an unreadable path and a device or pipe", async () => {
    for (const over of [
      { realpath: async () => Promise.reject(new Error("ENOENT")) },
      { canRead: async () => Promise.reject(new Error("EACCES")) },
      { stat: async () => other },
    ]) {
      const d = deps(over);
      expect(await createLocalFileActionHandlers(d).open(event, "/a/b")).toBe("refused");
      expect(d.openPath).not.toHaveBeenCalled();
    }
  });

  it("opens a known document or media type", async () => {
    for (const name of ["/a/report.PDF", "/a/shot.png", "/a/notes.md", "/a/data.json", "/a/main.go"]) {
      const d = deps();
      expect(await createLocalFileActionHandlers(d).open(event, name)).toBe("opened");
      expect(d.openPath).toHaveBeenCalledWith(name);
    }
  });

  it("reveals instead of opening a type that is not on the allowlist, one without an extension and a web page", async () => {
    for (const name of [
      "/a/x.hta",
      "/a/link.url",
      "/a/run.sh",
      "/a/Tool.EXE",
      "/a/page.html",
      "/a/logo.svg",
      "/a/data.xml",
      "/a/Makefile",
      "/a/x.pyw",
      "/a/x.desktop",
    ]) {
      const d = deps();
      expect(await createLocalFileActionHandlers(d).open(event, name)).toBe("revealed");
      expect(d.openPath).not.toHaveBeenCalled();
      expect(d.showItemInFolder).toHaveBeenCalledWith(name);
    }
  });

  it("reveals an executable file even with an allowed extension", async () => {
    const d = deps({ stat: async () => file(0o755) });
    expect(await createLocalFileActionHandlers(d).open(event, "/a/notes.txt")).toBe("revealed");
    expect(d.openPath).not.toHaveBeenCalled();
  });

  it("opens a folder in the file manager but reveals an app bundle", async () => {
    const d = deps({ stat: async () => dir });
    expect(await createLocalFileActionHandlers(d).open(event, "/a/docs")).toBe("opened");
    const bundle = deps({ stat: async () => dir });
    expect(await createLocalFileActionHandlers(bundle).open(event, "/a/Game.app")).toBe("revealed");
  });

  it("answers refused when the system cannot open the file", async () => {
    const d = deps({ openPath: async () => "no application" });
    expect(await createLocalFileActionHandlers(d).open(event, "/a/b.txt")).toBe("refused");
  });

  it("ignores the execute bit of a folder and on Windows, where the extension decides", () => {
    expect(isRunnable("/a/dir", dir, "linux")).toBe(false);
    expect(isRunnable("C:\\a\\b.txt", file(0o755), "win32")).toBe(false);
    expect(isRunnable("C:\\a\\b.bat", file(), "win32")).toBe(true);
  });
});
