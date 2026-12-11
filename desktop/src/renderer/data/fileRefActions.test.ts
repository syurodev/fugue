import { describe, expect, it } from "vitest";
import { copiedPath, fileActions } from "./fileRefActions";
import type { LocalFileVM } from "./localFile";

const file = (over: Partial<LocalFileVM> = {}): LocalFileVM => ({
  kind: "text",
  content: "",
  totalLines: 0,
  language: "go",
  truncated: false,
  sizeBytes: 1,
  resolvedPath: "/ws/a.go",
  rootRelativePath: "a.go",
  ...over,
});

describe("fileActions", () => {
  it("offers nothing until the host has answered", () => {
    expect(fileActions({ file: undefined, shell: true, canOpenInSlot: true })).toEqual([]);
  });

  it("lists every action for a file in the workspace", () => {
    expect(fileActions({ file: file(), shell: true, canOpenInSlot: true })).toEqual([
      "open-in-slot",
      "open-default",
      "reveal",
      "copy-path",
      "copy-relative-path",
    ]);
  });

  it("drops open and reveal without the preload bridge, and the slot outside a session", () => {
    expect(fileActions({ file: file(), shell: false, canOpenInSlot: false })).toEqual(["copy-path", "copy-relative-path"]);
  });

  it("has no relative path outside every workspace root", () => {
    expect(fileActions({ file: file({ rootRelativePath: "" }), shell: true, canOpenInSlot: true })).not.toContain("copy-relative-path");
  });

  it("does not open a folder in the File slot but still opens and reveals it", () => {
    expect(fileActions({ file: file({ kind: "directory" }), shell: true, canOpenInSlot: true })).toEqual([
      "open-default",
      "reveal",
      "copy-path",
      "copy-relative-path",
    ]);
  });

  it("still offers the actions for a binary or oversized file", () => {
    expect(fileActions({ file: file({ kind: "binary" }), shell: true, canOpenInSlot: true })).toContain("reveal");
    expect(fileActions({ file: file({ kind: "too_large" }), shell: true, canOpenInSlot: true })).toContain("open-in-slot");
  });
});

describe("copiedPath", () => {
  it("copies the canonical path or the root-relative one", () => {
    expect(copiedPath("copy-path", file())).toBe("/ws/a.go");
    expect(copiedPath("copy-relative-path", file())).toBe("a.go");
  });
});
