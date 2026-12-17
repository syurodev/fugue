import { describe, expect, it } from "vitest";
import type { ApiRequestDraftVM } from "../../../../data";
import { isBlankRow, kvToText, removeAt, sameDraft, setAt, textToKv, withoutBlank } from "./draftOps";

describe("bulk edit text", () => {
  it("writes one name: value per line and marks a disabled row", () => {
    expect(
      kvToText([
        { key: "Accept", value: "application/json", enabled: true },
        { key: "X-Off", value: "1", enabled: false },
      ]),
    ).toBe("Accept: application/json\n# X-Off: 1");
  });

  it("reads it back, keeping a colon inside a value and skipping blank lines", () => {
    expect(textToKv("Accept: a\n\n# X-Off: 1\nHost: example.com:8080\nbare")).toEqual([
      { key: "Accept", value: "a", enabled: true },
      { key: "X-Off", value: "1", enabled: false },
      { key: "Host", value: "example.com:8080", enabled: true },
      { key: "bare", value: "", enabled: true },
    ]);
  });
});

describe("rows", () => {
  it("replaces and removes one by position without touching the others", () => {
    expect(setAt([1, 2, 3], 1, 9)).toEqual([1, 9, 3]);
    expect(removeAt([1, 2, 3], 0)).toEqual([2, 3]);
  });

  it("treats a row with no key and no value as the blank row of the table", () => {
    expect(isBlankRow({ key: "", value: "", enabled: true })).toBe(true);
    expect(
      withoutBlank([
        { key: "", value: "", enabled: true },
        { key: "a", value: "", enabled: true },
      ]),
    ).toHaveLength(1);
  });
});

describe("sameDraft", () => {
  const base = { name: "r", method: "GET", url: "u", rest: { a: 1 } } as unknown as ApiRequestDraftVM;
  it("ignores what the editor never changes and sees what it writes", () => {
    expect(sameDraft(base, { ...base, rest: { a: 2 } as never })).toBe(true);
    expect(sameDraft(base, { ...base, url: "v" })).toBe(false);
  });
});
