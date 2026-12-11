import { describe, expect, it } from "vitest";
import { fuzzyMatchScore, mentionToken, pickedMentionEdit, rankMentionEntries, splitMentionQuery } from "./mentionMenuModel";

describe("mentionToken", () => {
  it("detects @ at start or after whitespace and ignores mid-word @ (emails)", () => {
    expect(mentionToken("@src/kit", 8)).toEqual({ start: 0, end: 8, query: "src/kit" });
    expect(mentionToken("check @Prompt", 13)).toEqual({ start: 6, end: 13, query: "Prompt" });
    expect(mentionToken("user@example.com", 16)).toBeUndefined();
    expect(mentionToken("@", 1)).toEqual({ start: 0, end: 1, query: "" });
    expect(mentionToken("hello", undefined)).toBeUndefined();
  });

  it("rejects path traversal segments", () => {
    expect(mentionToken("@../secret", 10)).toBeUndefined();
    expect(mentionToken("@src/../env", 11)).toBeUndefined();
  });
});

describe("splitMentionQuery", () => {
  it("splits directory path and search needle", () => {
    expect(splitMentionQuery("")).toEqual({ dirPath: "", needle: "" });
    expect(splitMentionQuery("Prompt")).toEqual({ dirPath: "", needle: "Prompt" });
    expect(splitMentionQuery("desktop/src/")).toEqual({ dirPath: "desktop/src", needle: "" });
    expect(splitMentionQuery("desktop/src/Pro")).toEqual({ dirPath: "desktop/src", needle: "Pro" });
  });
});

describe("fuzzyMatchScore and rankMentionEntries", () => {
  it("scores prefix > substring > fuzzy subsequence > no match", () => {
    expect(fuzzyMatchScore("PromptComposer.tsx", "Prompt")).toBeGreaterThan(fuzzyMatchScore("MyPrompt.tsx", "Prompt"));
    expect(fuzzyMatchScore("MyPrompt.tsx", "Prompt")).toBeGreaterThan(fuzzyMatchScore("P_r_o_m_p_t.tsx", "Prompt"));
    expect(fuzzyMatchScore("FileBadge.tsx", "xyz")).toBe(-1);
  });

  it("ranks directories before files when needle is empty and filters unsafe names", () => {
    const entries = [
      { name: "README.md", kind: "file", size: 120, ignored: false },
      { name: "src", kind: "dir", size: 0, ignored: false },
      { name: "..", kind: "dir", size: 0, ignored: false },
      { name: "package.json", kind: "file", size: 500, ignored: false },
    ];
    const ranked = rankMentionEntries(entries, "desktop", "");
    expect(ranked.map((r) => ({ path: r.path, isDir: r.isDir }))).toEqual([
      { path: "desktop/src", isDir: true },
      { path: "desktop/package.json", isDir: false },
      { path: "desktop/README.md", isDir: false },
    ]);
  });
});

describe("pickedMentionEdit", () => {
  it("appends trailing slash for directories and trailing space for files", () => {
    expect(pickedMentionEdit("open @de", { start: 5, end: 8 }, { path: "desktop", isDir: true })).toEqual({
      text: "open @desktop/",
      caret: 14,
    });
    expect(pickedMentionEdit("open @desktop/Pro now", { start: 5, end: 17 }, { path: "desktop/PromptComposer.tsx", isDir: false })).toEqual({
      text: "open @desktop/PromptComposer.tsx now",
      caret: 33,
    });
  });
});
