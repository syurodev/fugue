/** Parses what the go-to-line box takes: `line` or `line:column`, both 1-based. Null when it is not that. */
export function parseGoTo(input: string): { readonly line: number; readonly column?: number } | null {
  const m = /^\s*(\d+)\s*(?::\s*(\d+)\s*)?$/.exec(input);
  if (!m) return null;
  const line = Number(m[1]);
  if (!Number.isSafeInteger(line) || line < 1) return null;
  if (m[2] === undefined) return { line };
  const column = Number(m[2]);
  if (!Number.isSafeInteger(column) || column < 1) return null;
  return { line, column };
}
