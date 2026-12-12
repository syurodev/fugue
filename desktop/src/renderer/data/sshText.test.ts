import { describe, expect, it } from "vitest";
import { hasHiddenCharacters, VISIBLE_TEXT_MAX, visibleText } from "./sshText";

/** A code point by number, so this file holds no invisible characters. */
const cp = (n: number): string => String.fromCodePoint(n);

describe("visibleText (FUG-287)", () => {
  it("leaves an ordinary fingerprint alone", () => {
    expect(visibleText("SHA256:abc123+/=")).toBe("SHA256:abc123+/=");
  });

  it("makes control characters visible", () => {
    expect(visibleText("a\u0000b\u001b[31mc\nd\u007fe\u0085")).toBe("a<U+0000>b<U+001B>[31mc<U+000A>d<U+007F>e<U+0085>");
  });

  it("makes bidi characters visible, so a value cannot reorder what is read", () => {
    expect(visibleText(`SHA256:${cp(0x202e)}abc${cp(0x202c)}`)).toBe("SHA256:<U+202E>abc<U+202C>");
    expect(visibleText(`${cp(0x2066)}x${cp(0x2069)}${cp(0x200f)}${cp(0x061c)}`)).toBe("<U+2066>x<U+2069><U+200F><U+061C>");
  });

  it("makes zero-width characters, the BOM and separators visible", () => {
    expect(visibleText(`a${cp(0x200b)}b${cp(0xfeff)}c${cp(0x2028)}d`)).toBe("a<U+200B>b<U+FEFF>c<U+2028>d");
  });

  it("cuts a long value and still marks hidden characters before the cut", () => {
    const long = `${cp(0x202e)}${"a".repeat(VISIBLE_TEXT_MAX * 2)}`;
    const shown = visibleText(long);
    expect(shown.startsWith("<U+202E>aaa")).toBe(true);
    expect(shown.endsWith("\u2026")).toBe(true);
    expect(shown.length).toBeLessThan(VISIBLE_TEXT_MAX + 20);
  });

  it("makes the soft hyphen, tag characters and other format characters visible", () => {
    expect(visibleText(`a${cp(0x00ad)}b`)).toBe("a<U+00AD>b");
    expect(visibleText(`a${cp(0xe0041)}b`)).toBe("a<U+E0041>b");
    expect(visibleText(`a${cp(0x2062)}b`)).toBe("a<U+2062>b");
  });

  it("cuts by code point: a surrogate pair is never split", () => {
    const emoji = cp(0x1f510);
    const shown = visibleText(emoji.repeat(5), 3);
    expect(shown).toBe(`${emoji.repeat(3)}\u2026`);
    expect(hasHiddenCharacters(shown)).toBe(false);
  });

  it("reports whether a value carried a hidden character, repeatedly", () => {
    expect(hasHiddenCharacters("plain")).toBe(false);
    expect(hasHiddenCharacters(`a${cp(0x202e)}b`)).toBe(true);
    expect(hasHiddenCharacters(`a${cp(0x202e)}b`)).toBe(true);
  });
});
