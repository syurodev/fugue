import { describe, expect, it } from "vitest";
import { parseDiffFiles } from "./diffFiles";

const DIFF = [
  "diff --git a/a.go b/a.go",
  "index 1..2 100644",
  "--- a/a.go",
  "+++ b/a.go",
  "@@ -1,2 +1,2 @@",
  " keep",
  "-old",
  "+new",
  "diff --git a/b.txt b/b.txt",
  "@@ -5 +5,2 @@",
  " x",
  "+y",
].join("\n");

describe("team diff by file (DA-E13)", () => {
  it("splits a unified diff per file with old and new line numbers", () => {
    const files = parseDiffFiles(DIFF);
    expect(files.map((f) => f.path)).toEqual(["a.go", "b.txt"]);
    const lines = files[0]?.lines ?? [];
    expect(lines.map((l) => l.type)).toEqual(["hunk", "context", "remove", "add"]);
    expect(lines[2]).toMatchObject({ oldLine: 2 });
    expect(lines[3]).toMatchObject({ newLine: 2 });
  });

  it("gives no file for an empty diff and keeps a hunk without a header under one file", () => {
    expect(parseDiffFiles("")).toEqual([]);
    expect(parseDiffFiles("@@ -1 +1 @@\n-a\n+b").map((f) => f.path)).toEqual(["diff"]);
  });
});
