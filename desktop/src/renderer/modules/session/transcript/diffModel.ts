import type { DiffLine } from "../../../../kit";

const HUNK = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/;

/** A unified diff as lines with their old and new numbers. File headers (`---`, `+++`, `diff`, `index`) are dropped. */
export function parseUnifiedDiff(text: string): DiffLine[] {
  const out: DiffLine[] = [];
  let oldLine = 0;
  let newLine = 0;
  let inHunk = false;
  for (const raw of text.split("\n")) {
    const hunk = HUNK.exec(raw);
    if (hunk) {
      oldLine = Number(hunk[1]);
      newLine = Number(hunk[2]);
      inHunk = true;
      out.push({ type: "hunk", content: raw });
      continue;
    }
    if (!inHunk) {
      // A diff without hunk headers: treat every +/- line as a change.
      if (raw.startsWith("+++") || raw.startsWith("---") || raw.startsWith("diff ") || raw.startsWith("index ")) continue;
    }
    if (raw.startsWith("+") && !raw.startsWith("+++")) out.push({ type: "add", content: raw.slice(1), newLine: newLine++ || undefined });
    else if (raw.startsWith("-") && !raw.startsWith("---")) out.push({ type: "remove", content: raw.slice(1), oldLine: oldLine++ || undefined });
    else if (raw.startsWith(" ")) out.push({ type: "context", content: raw.slice(1), oldLine: oldLine++ || undefined, newLine: newLine++ || undefined });
  }
  return out;
}
