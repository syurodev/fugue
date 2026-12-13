// Where the editor jumps when a statement fails (FUG-293). The server reports a 1-based character position inside the statement it ran. The text
// of that statement is untrusted and the position too: the offset is clamped into the statement, and into the document, so a wrong or huge
// number can never select outside it.

/**
 * The offset in the document, counted in UTF-16 units, of the character at `position` of the statement that starts at `start` and ends at `end`
 * (the host counts characters, not units). Null when the server gave none. A position past the end of the statement is its end.
 */
export function errorOffset(doc: string, start: number, end: number, position: number): number | null {
  if (!Number.isFinite(position) || position < 1) return null;
  const from = Math.min(Math.max(start, 0), doc.length);
  const to = Math.min(Math.max(end, from), doc.length);
  let offset = from;
  let characters = 1;
  while (characters < position && offset < to) {
    const point = doc.codePointAt(offset) ?? 0;
    offset += point > 0xffff ? 2 : 1;
    characters++;
  }
  return Math.min(offset, to);
}
