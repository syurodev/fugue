import { describe, expect, it } from "vitest";
import { closeFileTab, MAX_FILE_TABS, mergeFileTabs } from "./fileTabs";

const tab = (path: string, extra: { line?: number; diff?: string } = {}) => ({ path, ...extra });

describe("mergeFileTabs", () => {
  it("adds a file as a tab and makes it the active one", () => {
    expect(mergeFileTabs([tab("a.go")], [tab("b.go")])).toEqual({ files: [tab("a.go"), tab("b.go")], active: "b.go" });
  });

  it("focuses the tab of a file that is already open instead of adding another, and moves it to the new line", () => {
    const out = mergeFileTabs([tab("a.go", { line: 1 }), tab("b.go")], [tab("a.go", { line: 40 })]);
    expect(out.files).toEqual([tab("a.go", { line: 40 }), tab("b.go")]);
    expect(out.active).toBe("a.go");
  });

  it("keeps the diff of an edit when the file is opened again from a read", () => {
    const out = mergeFileTabs([tab("a.go", { diff: "@@ -1 +1 @@" })], [tab("a.go")]);
    expect(out.files[0]?.diff).toBe("@@ -1 +1 @@");
    expect(mergeFileTabs([tab("a.go", { diff: "old" })], [tab("a.go", { diff: "new" })]).files[0]?.diff).toBe("new");
  });

  it("drops the oldest tab past the limit, never the one being opened", () => {
    const many = Array.from({ length: MAX_FILE_TABS }, (_, i) => tab(`f${i}.go`));
    const out = mergeFileTabs(many, [tab("new.go")]);
    expect(out.files).toHaveLength(MAX_FILE_TABS);
    expect(out.files[0]?.path).toBe("f1.go");
    expect(out.files.at(-1)?.path).toBe("new.go");
  });
});

describe("closeFileTab", () => {
  const files = [tab("a"), tab("b"), tab("c")];

  it("keeps the active tab when another one closes", () => {
    expect(closeFileTab(files, "a", "c")).toEqual({ files: [tab("a"), tab("b")], active: "a" });
  });

  it("moves to the left neighbour, else the right one, when the active tab closes", () => {
    expect(closeFileTab(files, "b", "b").active).toBe("a");
    expect(closeFileTab(files, "a", "a").active).toBe("b");
    expect(closeFileTab([tab("a")], "a", "a")).toEqual({ files: [], active: undefined });
  });

  it("ignores a path that is not open", () => {
    expect(closeFileTab(files, "a", "zzz")).toEqual({ files, active: "a" });
  });
});
