import { describe, expect, it } from "vitest";
import { applyInlineFormat, continueListOnNewline, createLongPasteFile, shouldConvertLongPasteToFile } from "./promptEditorModel";

describe("continueListOnNewline", () => {
  it("increments numbered list items and preserves indentation", () => {
    const value = "  1. First item";
    const res = continueListOnNewline(value, value.length, value.length);
    expect(res).toEqual({
      value: "  1. First item\n  2. ",
      selectionStart: "  1. First item\n  2. ".length,
      selectionEnd: "  1. First item\n  2. ".length,
    });
  });

  it("continues unordered lists (- and *)", () => {
    const dash = "- Alpha";
    expect(continueListOnNewline(dash, dash.length, dash.length)?.value).toBe("- Alpha\n- ");

    const star = "  * Beta";
    expect(continueListOnNewline(star, star.length, star.length)?.value).toBe("  * Beta\n  * ");
  });

  it("exits list when pressing Shift+Enter on an empty list item", () => {
    const orderedEmpty = "1. First\n2. ";
    const res = continueListOnNewline(orderedEmpty, orderedEmpty.length, orderedEmpty.length);
    expect(res).toEqual({
      value: "1. First\n",
      selectionStart: "1. First\n".length,
      selectionEnd: "1. First\n".length,
    });

    const bulletEmpty = "- First\n- ";
    const res2 = continueListOnNewline(bulletEmpty, bulletEmpty.length, bulletEmpty.length);
    expect(res2).toEqual({
      value: "- First\n",
      selectionStart: "- First\n".length,
      selectionEnd: "- First\n".length,
    });
  });

  it("returns undefined for non-list lines or non-collapsed selections", () => {
    expect(continueListOnNewline("Plain text", 10, 10)).toBeUndefined();
    expect(continueListOnNewline("1. Item", 3, 7)).toBeUndefined();
  });
});

describe("applyInlineFormat", () => {
  it("toggles bold, italic, and inline code", () => {
    expect(applyInlineFormat("hello world", 6, 11, "bold")).toEqual({
      value: "hello **world**",
      selectionStart: 8,
      selectionEnd: 13,
    });
    expect(applyInlineFormat("hello **world**", 8, 13, "bold")).toEqual({
      value: "hello world",
      selectionStart: 6,
      selectionEnd: 11,
    });

    expect(applyInlineFormat("hello world", 6, 11, "italic").value).toBe("hello *world*");
    expect(applyInlineFormat("hello world", 6, 11, "code").value).toBe("hello `world`");
  });

  it("wraps multiline code selections in fenced code blocks", () => {
    const input = "run:\nconst a = 1;\nconst b = 2;";
    const res = applyInlineFormat(input, 5, input.length, "code");
    expect(res.value).toBe("run:\n```\nconst a = 1;\nconst b = 2;\n```");
  });

  it("formats links and selects the url placeholder", () => {
    const res = applyInlineFormat("see docs here", 4, 8, "link");
    expect(res.value).toBe("see [docs](url) here");
    expect(res.value.slice(res.selectionStart, res.selectionEnd)).toBe("url");
  });

  it("toggles numbered list across selected lines", () => {
    const numbered = applyInlineFormat("alpha\nbeta", 0, 10, "list");
    expect(numbered.value).toBe("1. alpha\n2. beta");
    const stripped = applyInlineFormat(numbered.value, numbered.selectionStart, numbered.selectionEnd, "list");
    expect(stripped.value).toBe("alpha\nbeta");
  });
});

describe("long paste conversion", () => {
  it("detects long pastes by character or line threshold", () => {
    expect(shouldConvertLongPasteToFile("short text")).toBe(false);
    expect(shouldConvertLongPasteToFile("a".repeat(2000))).toBe(true);
    expect(shouldConvertLongPasteToFile(Array.from({ length: 25 }, (_, i) => `line ${i}`).join("\n"))).toBe(true);
  });

  it("picks unique pasted-snippet filenames", () => {
    const first = createLongPasteFile("hello", []);
    expect(first.name).toBe("pasted-snippet.txt");
    expect(first.type).toBe("text/plain");

    const second = createLongPasteFile("hello", ["pasted-snippet.txt", "pasted-snippet-2.txt"]);
    expect(second.name).toBe("pasted-snippet-3.txt");
  });
});
