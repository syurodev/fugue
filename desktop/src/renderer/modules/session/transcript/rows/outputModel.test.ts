import { describe, expect, it } from "vitest";
import { firstReasonLine, prepareOutput } from "./outputModel";

const E = "\u001b";

describe("prepareOutput", () => {
  it("leaves plain output as text with no tokens, tabs as spaces", () => {
    expect(prepareOutput("a\tb")).toEqual({ text: "a    b", ansiTokens: undefined });
  });

  it("turns go test colours into tokens over the stripped text", () => {
    const out = prepareOutput(`${E}[32mok${E}[0m  pkg\n${E}[1;31m--- FAIL${E}[0m`);
    expect(out.text).toBe("ok  pkg\n--- FAIL");
    expect(out.ansiTokens).toEqual([
      [
        { text: "ok", role: "plain", ansi: { color: "green", bold: undefined, dim: undefined } },
        { text: "  pkg", role: "plain" },
      ],
      [{ text: "--- FAIL", role: "plain", ansi: { color: "red", bold: true, dim: undefined } }],
    ]);
  });

  it("keeps one token list per text line so the block can index them", () => {
    const out = prepareOutput(`${E}[2K${E}[33mw${E}[0m\n\nlast`);
    expect(out.ansiTokens?.length).toBe(out.text.split("\n").length);
  });

  it("drops a malformed sequence without leaving escape bytes in the text", () => {
    const out = prepareOutput(`x${E}[31`);
    expect(out.text).toBe("x");
    expect(out.text.includes(E)).toBe(false);
  });
});

describe("firstReasonLine", () => {
  it("skips blank lines and never shows escape sequences", () => {
    expect(firstReasonLine(`\n  ${E}[1m=== RUN${E}[0m  TestGuard\nnext`)).toBe("=== RUN  TestGuard");
    expect(firstReasonLine("")).toBe("");
  });
});
