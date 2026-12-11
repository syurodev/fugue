import { describe, expect, it } from "vitest";
import { item } from "./fixtures";
import { isEmptyTurnDiff, isTurnDiffItem, parseFileChange, summarizeTurnDiff, turnDiffChangedFiles } from "./turnDiffModel";

const turnDiff = (meta: Parameters<typeof item>[0]["meta"], view: Parameters<typeof item>[0]["view"] = {}) =>
  item({ id: "td1", kind: "turn_diff", sequence: 1, meta, view });

describe("turn diff row model (FUG-196)", () => {
  it("counts changed files across every change kind from the metadata", () => {
    const counted = turnDiff({ filesAdded: 1, filesModified: 2, filesDeleted: 0, filesRenamed: 3 });
    expect(turnDiffChangedFiles(counted)).toBe(6);
    expect(isTurnDiffItem(counted)).toBe(true);
    expect(isTurnDiffItem(item({ id: "n", kind: "notice", sequence: 1 }))).toBe(false);
  });

  it("calls a turn diff with no changed files empty, whatever its status says", () => {
    expect(isEmptyTurnDiff(turnDiff({ status: "complete" }))).toBe(true);
    // A snapshot that failed or expired records no edits either: nothing to show.
    expect(isEmptyTurnDiff(turnDiff({ status: "unavailable" }))).toBe(true);
    expect(isEmptyTurnDiff(turnDiff({ status: "expired" }))).toBe(true);
    expect(isEmptyTurnDiff(turnDiff({ filesAdded: 0, filesModified: 1, filesDeleted: 0, filesRenamed: 0 }))).toBe(false);
  });

  it("keeps counting while the vault is locked: the counts are metadata, the file list is not", () => {
    const locked = turnDiff({ filesModified: 2, linesAdded: 7, linesRemoved: 1 }, { files: [] });
    const summary = summarizeTurnDiff(locked);
    expect(summary.label).toBe("Turn diff · 2 files");
    expect(summary.files).toEqual([]);
  });

  it("summarizes the label, the sealed file list and the partial and overlapped flags", () => {
    const one = summarizeTurnDiff(
      turnDiff({ filesAdded: 1, linesAdded: 4, status: "complete" }, { files: [{ header: "added internal/git/guard.go", added: 4, removed: 0 }] }),
    );
    expect(one.label).toBe("Turn diff · 1 file");
    expect(one.files).toEqual([{ header: "added internal/git/guard.go", added: 4, removed: 0 }]);
    expect(one.partial).toBe(false);
    expect(one.overlapped).toBe(false);

    const partial = summarizeTurnDiff(
      turnDiff({ filesModified: 4, status: "partial", overlapped: true }, { files: [{ header: "modified a.ts", added: 2, removed: 2 }] }),
    );
    expect(partial.label).toBe("Turn diff · 4 files");
    expect(partial.partial).toBe(true);
    expect(partial.overlapped).toBe(true);
  });
});

describe("parseFileChange", () => {
  it("reads the kind and the path of a sealed file line", () => {
    expect(parseFileChange("added internal/git/guard.go")).toEqual({ kind: "added", path: "internal/git/guard.go" });
    expect(parseFileChange("deleted a b.txt")).toEqual({ kind: "deleted", path: "a b.txt" });
    expect(parseFileChange("renamed old.go -> pkg/new.go")).toEqual({ kind: "renamed", path: "pkg/new.go" });
  });

  it("has no path for a line in another shape", () => {
    expect(parseFileChange("changed x.go")).toBeUndefined();
    expect(parseFileChange("modified ")).toBeUndefined();
  });
});
