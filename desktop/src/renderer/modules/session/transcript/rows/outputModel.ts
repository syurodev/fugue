// What an output block draws (FUG-201): terminal output with ANSI colours becomes styled tokens over
// its stripped text, so copy gives the plain text and the syntax highlighter is skipped.

import { hasAnsi, parseAnsi, type SyntaxToken, stripAnsi } from "../../../../../kit";
import { untab } from "../../../../markdown";

export interface PreparedOutput {
  /** The text shown and copied: tabs as spaces, escape sequences removed. */
  readonly text: string;
  /** One token list per line when the output carried ANSI styling; undefined for plain text. */
  readonly ansiTokens: readonly (readonly SyntaxToken[])[] | undefined;
}

export function prepareOutput(code: string): PreparedOutput {
  const spaced = untab(code);
  if (!hasAnsi(spaced)) return { text: spaced, ansiTokens: undefined };
  const lines = parseAnsi(spaced);
  const ansiTokens = lines.map((line) =>
    line.map(
      (span): SyntaxToken => ({
        text: span.text,
        role: "plain",
        ...(span.color || span.bold || span.dim ? { ansi: { color: span.color, bold: span.bold, dim: span.dim } } : {}),
      }),
    ),
  );
  const text = lines.map((line) => line.map((span) => span.text).join("")).join("\n");
  return { text, ansiTokens };
}

/** First non-empty line of the output without escape sequences: the reason a failed row gives. */
export function firstReasonLine(text: string): string {
  return (
    stripAnsi(text)
      .split("\n")
      .map((l) => l.trim())
      .find(Boolean) ?? ""
  );
}
