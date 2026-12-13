// Text that crosses from a server or a config file into the screen (FUG-287, FUG-291). Fingerprints, error codes and
// names are untrusted: they render as text only (never as markup or a link), and a control or bidirectional
// character is replaced by a visible `<U+XXXX>` marker, so a value cannot reorder what the user reads or hide
// part of it.

/**
 * Every control (Cc) and format (Cf) character: C0, C1, DEL, the soft hyphen, the Arabic letter mark, zero-width
 * characters, the bidi embeddings, overrides, isolates and marks, the BOM and the invisible operators; plus the line and
 * paragraph separators, which are neither. Also the characters that draw as blank without being Cc or Cf: every space
 * separator but the plain space (the no-break space, the ideographic space), the Hangul fillers, the braille blank, and a run of
 * three or more combining marks, which can stack over a letter until it is unreadable.
 */
const HIDDEN = /[\p{Cc}\p{Cf}\u2028\u2029\u3164\u115F\u1160\uFFA0\u2800]|(?! )\p{Zs}|\p{Mn}{3,}/gu;

/** The longest fingerprint or code shown in one piece; a longer value is cut and marked. */
export const VISIBLE_TEXT_MAX = 200;

const marker = (char: string): string => `<U+${(char.codePointAt(0) ?? 0).toString(16).toUpperCase().padStart(4, "0")}>`;

/** `text` with every control and bidi character made visible, cut at `max` characters. */
export function visibleText(text: string, max: number = VISIBLE_TEXT_MAX): string {
  // Cut by code point, so a surrogate pair is never split into two broken halves.
  const points = Array.from(text);
  const cut = points.length > max ? `${points.slice(0, max).join("")}\u2026` : text;
  return cut.replace(HIDDEN, (run) => Array.from(run, marker).join(""));
}

/** True when `visibleText` would change the text: the value carried a hidden character. */
export function hasHiddenCharacters(text: string): boolean {
  HIDDEN.lastIndex = 0;
  return HIDDEN.test(text);
}
