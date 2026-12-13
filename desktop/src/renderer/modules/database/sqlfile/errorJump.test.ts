import { describe, expect, it } from "vitest";
import { errorOffset } from "./errorJump";

describe("where the editor jumps to an error", () => {
  const doc = "SELECT 1;\nSELECT * FROM missing_table;\nSELECT 3";
  const start = 10;
  const end = 38;

  it("counts the 1-based position from the start of the statement", () => {
    expect(errorOffset(doc, start, end, 1)).toBe(start);
    expect(errorOffset(doc, start, end, 15)).toBe(start + 14);
    expect(doc.slice(errorOffset(doc, start, end, 15) ?? 0).startsWith("missing_table")).toBe(true);
  });

  it("has no jump when the server gave no position", () => {
    expect(errorOffset(doc, start, end, 0)).toBeNull();
    expect(errorOffset(doc, start, end, -4)).toBeNull();
    expect(errorOffset(doc, start, end, Number.NaN)).toBeNull();
  });

  it("clamps a position past the statement to its end, and never past the document", () => {
    expect(errorOffset(doc, start, end, 9999)).toBe(end);
    expect(errorOffset(doc, start, 9999, 9999)).toBe(doc.length);
    expect(errorOffset(doc, 9999, 9999, 3)).toBe(doc.length);
    expect(errorOffset(doc, -5, 4, 2)).toBe(1);
  });

  it("counts characters, not UTF-16 units, as the server does", () => {
    const text = "SELECT '😀' FROM t";
    // The 11th character is the space after the closing quote: the emoji before it is one character of two units.
    expect(errorOffset(text, 0, text.length, 11)).toBe(11);
    expect(text.slice(11, 12)).toBe(" ");
  });
});
