import { describe, expect, it } from "vitest";
import { clipLines, foldLabel } from "./codeBlockModel";

describe("clipLines", () => {
  it("never folds without a limit or within it", () => {
    expect(clipLines(500, undefined, false)).toEqual({ shown: 500, hidden: 0, collapsible: false });
    expect(clipLines(40, 40, false)).toEqual({ shown: 40, hidden: 0, collapsible: false });
  });

  it("folds a long block to the limit and counts what is hidden", () => {
    expect(clipLines(100, 40, false)).toEqual({ shown: 40, hidden: 60, collapsible: true });
  });

  it("shows everything once expanded but stays collapsible so it can fold back", () => {
    expect(clipLines(100, 40, true)).toEqual({ shown: 100, hidden: 0, collapsible: true });
  });
});

describe("foldLabel", () => {
  it("names the hidden lines, singular and plural, and the way back", () => {
    expect(foldLabel(clipLines(100, 40, false), false)).toBe("Show full output (60 more lines)");
    expect(foldLabel(clipLines(41, 40, false), false)).toBe("Show full output (1 more line)");
    expect(foldLabel(clipLines(100, 40, true), true)).toBe("Collapse output");
  });
});
