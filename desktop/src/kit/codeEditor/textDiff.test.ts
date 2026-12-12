import { describe, expect, it } from "vitest";
import { parseGoTo } from "./gotoLine";
import { minimalChange, type TextChange } from "./textDiff";

const apply = (text: string, c: TextChange | null): string => (c ? text.slice(0, c.from) + c.insert + text.slice(c.to) : text);

describe("minimalChange", () => {
  it("is null for equal texts", () => {
    expect(minimalChange("a\nb", "a\nb")).toBeNull();
  });

  it.each([
    ["an insert in the middle", "one\nthree", "one\ntwo\nthree"],
    ["a delete at the end", "one\ntwo", "one"],
    ["an append", "one", "one\ntwo"],
    ["a replace", "abcdef", "abXYef"],
    ["a change in repeated text", "aaaa", "aaaaa"],
    ["everything", "abc", "xyz"],
    ["from empty", "", "text"],
    ["to empty", "text", ""],
  ])("turns the text into the new one with %s", (_, before, after) => {
    expect(apply(before, minimalChange(before, after))).toBe(after);
  });

  it("touches only what differs, so text before the change keeps its offsets", () => {
    expect(minimalChange("keep this\nold line\nkeep that", "keep this\nnew line\nkeep that")).toEqual({ from: 10, to: 13, insert: "new" });
  });

  it("never cuts a surrogate pair in half", () => {
    const before = "a\u{1F600}b";
    const after = "a\u{1F601}b";
    const change = minimalChange(before, after);
    expect(apply(before, change)).toBe(after);
    expect(change).toEqual({ from: 1, to: 3, insert: "\u{1F601}" });
  });
});

describe("parseGoTo", () => {
  it.each([
    ["42", { line: 42 }],
    ["  7 ", { line: 7 }],
    ["12:5", { line: 12, column: 5 }],
    ["12 : 5", { line: 12, column: 5 }],
  ])("reads %j", (input, out) => {
    expect(parseGoTo(input)).toEqual(out);
  });

  it.each(["", "0", "-3", "a", "3:", ":4", "3:0", "1.5", "1:2:3", "99999999999999999999"])("refuses %j", (input) => {
    expect(parseGoTo(input)).toBeNull();
  });
});
