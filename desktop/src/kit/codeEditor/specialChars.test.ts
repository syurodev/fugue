import { describe, expect, it } from "vitest";
import { hasHiddenCharacters } from "../visibleText";
import { LINE_SPECIAL_CHARS } from "./specialChars";

describe("the filter input's special characters", () => {
  const chars = [..."\u200b\u200c\u200d\u200e\u200f", ..."\u202a\u202b\u202c\u202d\u202e", "\u2060", ..."\u2066\u2067\u2068\u2069", "\ufeff"];
  it("covers the zero-width, bidi, word joiner and byte order mark characters", () => {
    for (const c of chars) expect(LINE_SPECIAL_CHARS.test(c)).toBe(true);
  });
  it("covers what visibleText makes visible in that range, and leaves plain text alone", () => {
    for (const c of chars) expect(hasHiddenCharacters(c)).toBe(true);
    for (const c of ["a", " ", "\u00e9", "\u20ac"]) expect(LINE_SPECIAL_CHARS.test(c)).toBe(false);
  });
});
