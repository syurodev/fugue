import { describe, expect, it } from "vitest";
import { applySgr, hasAnsi, parseAnsi, stripAnsi } from "./ansi";

const E = "\u001b";

describe("parseAnsi", () => {
  it("returns plain text as one unstyled span per line", () => {
    expect(parseAnsi("ok\nfail")).toEqual([[{ text: "ok" }], [{ text: "fail" }]]);
    expect(parseAnsi("")).toEqual([[]]);
  });

  it("colours a span and resets it", () => {
    expect(parseAnsi(`${E}[31mFAIL${E}[0m done`)).toEqual([[{ text: "FAIL", color: "red" }, { text: " done" }]]);
    expect(parseAnsi(`${E}[32mok${E}[m x`)).toEqual([[{ text: "ok", color: "green" }, { text: " x" }]]);
  });

  it("combines bold with a colour and clears intensity with 22", () => {
    expect(parseAnsi(`${E}[1;33mwarn${E}[22m still${E}[39m plain`)).toEqual([
      [{ text: "warn", color: "yellow", bold: true }, { text: " still", color: "yellow" }, { text: " plain" }],
    ]);
    expect(parseAnsi(`${E}[2mquiet`)).toEqual([[{ text: "quiet", dim: true }]]);
  });

  it("keeps the style across lines until reset", () => {
    expect(parseAnsi(`${E}[36ma\nb${E}[0m`)).toEqual([[{ text: "a", color: "cyan" }], [{ text: "b", color: "cyan" }]]);
  });

  it("maps bright colours to their hue and bright black to black", () => {
    expect(parseAnsi(`${E}[91mx`)[0]?.[0]?.color).toBe("red");
    expect(parseAnsi(`${E}[90mx`)[0]?.[0]?.color).toBe("black");
  });

  it("drops backgrounds and other attributes without printing them", () => {
    expect(parseAnsi(`${E}[41;4;7mx${E}[0m`)).toEqual([[{ text: "x" }]]);
  });

  it("skips 256-colour and truecolour parameters whole", () => {
    expect(parseAnsi(`${E}[38;5;196mx`)).toEqual([[{ text: "x" }]]);
    expect(parseAnsi(`${E}[38;2;255;0;0;1mx`)).toEqual([[{ text: "x", bold: true }]]);
    expect(parseAnsi(`${E}[38:2::1:2:3mx`)).toEqual([[{ text: "x" }]]);
  });

  it("strips non-SGR CSI sequences", () => {
    expect(stripAnsi(`a${E}[2Kb${E}[1;1Hc${E}[?25ld`)).toBe("abcd");
  });

  it("strips OSC sequences ended by BEL or ST and ends an unterminated one at the line", () => {
    expect(stripAnsi(`a${E}]0;title\u0007b`)).toBe("ab");
    expect(stripAnsi(`a${E}]8;;https://x${E}\\b`)).toBe("ab");
    expect(stripAnsi(`a${E}]0;oops\nb`)).toBe("a\nb");
  });

  it("drops malformed and stray escapes cleanly", () => {
    expect(stripAnsi(`a${E}`)).toBe("a");
    expect(stripAnsi(`a${E}[`)).toBe("a");
    expect(stripAnsi(`a${E}[31\nb`)).toBe("a\nb");
    expect(stripAnsi(`a${E}cb`)).toBe("ab");
    expect(stripAnsi(`a${E}[31;mb`)).toBe("ab");
  });

  it("treats CRLF as one newline and drops a bare carriage return", () => {
    expect(stripAnsi("a\r\nb\rc")).toBe("a\nbc");
  });
});

describe("applySgr", () => {
  it("ignores unknown and non-numeric codes", () => {
    expect(applySgr({ color: "red" }, "99;x;1")).toEqual({ color: "red", bold: true });
  });

  it("resets on an empty list", () => {
    expect(applySgr({ color: "red", bold: true }, "")).toEqual({});
  });
});

describe("hasAnsi", () => {
  it("detects the escape byte only", () => {
    expect(hasAnsi(`${E}[0m`)).toBe(true);
    expect(hasAnsi("[31m not an escape")).toBe(false);
  });
});
