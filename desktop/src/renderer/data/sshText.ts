// Text that crosses from an SSH server or a config file into the screen (FUG-287). Fingerprints, error codes and
// names are untrusted: they render as text only (never as markup or a link), and a control or bidirectional
// character is replaced by a visible `<U+XXXX>` marker, so a value cannot reorder what the user reads or hide
// part of it.

/** C0 and C1 controls, DEL, the bidi embeddings, overrides and isolates and marks, zero-width characters, the BOM and line or paragraph separators. */
// biome-ignore lint/suspicious/noControlCharactersInRegex: finding control characters is the purpose of this pattern
const HIDDEN = /[\u0000-\u001f\u007f-\u009f\u00ad\u061c\u200b-\u200f\u2028-\u202e\u2060-\u2069\ufeff]/gu;

/** The longest fingerprint or code shown in one piece; a longer value is cut and marked. */
export const VISIBLE_TEXT_MAX = 200;

const marker = (char: string): string => `<U+${(char.codePointAt(0) ?? 0).toString(16).toUpperCase().padStart(4, "0")}>`;

/** `text` with every control and bidi character made visible, cut at `max` characters. */
export function visibleText(text: string, max: number = VISIBLE_TEXT_MAX): string {
  const cut = text.length > max ? `${text.slice(0, max)}…` : text;
  return cut.replace(HIDDEN, marker);
}

/** True when `visibleText` would change the text: the value carried a hidden character. */
export function hasHiddenCharacters(text: string): boolean {
  HIDDEN.lastIndex = 0;
  return HIDDEN.test(text);
}
