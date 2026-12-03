import type { DiffLine } from "../../../kit";

export interface DiffFile {
  readonly path: string;
  readonly lines: readonly DiffLine[];
}

const HUNK = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/;
const FILE_HEADER = /^diff --git a\/(.+?) b\/(.+)$/;

/**
 * A unified diff split by file, each file as numbered lines. The diff is the
 * host's text of an agent's work: it is only ever drawn as text.
 */
export function parseDiffFiles(text: string): readonly DiffFile[] {
  const files: { path: string; lines: DiffLine[] }[] = [];
  let current: { path: string; lines: DiffLine[] } | null = null;
  let oldLine = 0;
  let newLine = 0;
  let inHunk = false;
  const open = (path: string): { path: string; lines: DiffLine[] } => {
    const file = { path, lines: [] };
    files.push(file);
    inHunk = false;
    return file;
  };
  for (const raw of text.split("\n")) {
    const header = FILE_HEADER.exec(raw);
    if (header) {
      current = open(header[2] ?? header[1] ?? "");
      continue;
    }
    const hunk = HUNK.exec(raw);
    if (hunk) {
      current ??= open("diff");
      oldLine = Number(hunk[1]);
      newLine = Number(hunk[2]);
      inHunk = true;
      current?.lines.push({ type: "hunk", content: raw });
      continue;
    }
    if (!inHunk) continue;
    if (raw.startsWith("+")) current?.lines.push({ type: "add", content: raw.slice(1), newLine: newLine++ });
    else if (raw.startsWith("-")) current?.lines.push({ type: "remove", content: raw.slice(1), oldLine: oldLine++ });
    else if (raw.startsWith(" ")) current?.lines.push({ type: "context", content: raw.slice(1), oldLine: oldLine++, newLine: newLine++ });
  }
  return files.filter((f) => f.lines.length > 0);
}
