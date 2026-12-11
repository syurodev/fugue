// File references in the transcript (FUG-261): which text names a file, which range of it to preview, and how a
// user's @mention reads. Pure, so the table is testable without a DOM. A path found here is untrusted data: this
// file only decides what looks like one; whether it exists and may be read is the host's call.

/** A file a message names, with the line or line range it points at. */
export interface FileRefParts {
  readonly path: string;
  readonly line?: number;
  readonly lineEnd?: number;
}

/** What opening a reference asks of the File slot. */
export interface FileRefTarget extends FileRefParts {
  /** The unified diff of the tool call that edited the file, offered as a Diff view beside the file. */
  readonly diff?: string;
}

const SEGMENT = String.raw`[\w.@+()\[\]-]+`;
const EXTENSION = String.raw`\.[A-Za-z0-9]{1,10}`;
const BARE_NAME = String.raw`[\w-][\w.-]{0,59}\.[A-Za-z]{1,6}`;
// A path with a directory part (relative, `./`, `../`, `~/` or absolute) ending in a file with an extension, or a bare file name.
const PATH = String.raw`(?:(?:~|\.{1,2})?/)?(?:${SEGMENT}/)+${SEGMENT}${EXTENSION}|${BARE_NAME}`;
const FILE_REF = new RegExp(String.raw`^(${PATH})(?::(\d+)(?:-(\d+)|:\d+)?)?$`);
const LINE_SPEC = /^(\d+)(?:-(\d+))?$/;
/** A dotted word that is not a file: a Latin abbreviation or a version. */
const NOT_A_FILE = /^(?:e\.g|i\.e|etc|vs|a\.k\.a)$/i;

/** Lines of a `270` or `270-285` range; empty when the text is not one. */
export function parseLineSpec(spec: string | undefined): { readonly line?: number; readonly lineEnd?: number } {
  const m = spec ? LINE_SPEC.exec(spec) : null;
  if (!m?.[1]) return {};
  const line = Number(m[1]);
  const end = m[2] ? Number(m[2]) : 0;
  return end > line ? { line, lineEnd: end } : { line };
}

/** A code span that names a file, as `path` with an optional `:line`, `:start-end` or `:line:column`; undefined for any other code. */
export function parseFileRef(code: string): (FileRefParts & { readonly lines?: string }) | undefined {
  const text = code.trim();
  if (text.includes("://") || text.length > 512) return undefined;
  const m = FILE_REF.exec(text);
  const path = m?.[1];
  if (!path || NOT_A_FILE.test(path)) return undefined;
  const first = m?.[2];
  if (!first) return { path };
  const last = m?.[3];
  const lines = last ? `${first}-${last}` : first;
  return { path, lines, ...parseLineSpec(lines) };
}

/** How many lines the hover card shows. */
export const SNIPPET_LINES = 15;

/** The 1-based inclusive range the hover card reads: about `SNIPPET_LINES` lines around the referenced line, or from the top. */
export function snippetRange(line: number | undefined, lineEnd?: number): { readonly start: number; readonly end: number } {
  if (!line || line < 1) return { start: 1, end: SNIPPET_LINES };
  const last = lineEnd && lineEnd > line ? Math.min(lineEnd, line + SNIPPET_LINES - 1) : line;
  const before = Math.floor((SNIPPET_LINES - (last - line + 1)) / 3);
  const start = Math.max(1, line - Math.max(before, 0));
  return { start, end: start + SNIPPET_LINES - 1 };
}

/** One key for a path of one session: the File slot's tab and the missing-file cache share it. */
export function fileRefKey(workspaceId: string, rootName: string, path: string): string {
  return `${workspaceId}\u0000${rootName}\u0000${path}`;
}

/** "812 B", "4.2 KB", "1.0 MB". */
export function formatFileSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/** A piece of a user's message: plain text, or an `@mention` of a file or folder. */
export type MentionSegment =
  | { readonly type: "text"; readonly text: string }
  | { readonly type: "mention"; readonly raw: string; readonly path: string; readonly folder: boolean; readonly line?: number; readonly lineEnd?: number };

const MENTION = /(^|\s)@([^\s@]+)/g;
const TRAILING_PUNCTUATION = /[.,;:!?)\]}'"]+$/;
const MENTION_PATH = /^(?:~\/|\.{0,2}\/)?[\w.@+()[\]-]+(?:\/[\w.@+()[\]-]*)*$/;

function mentionOf(word: string): Omit<Extract<MentionSegment, { type: "mention" }>, "type" | "raw"> | undefined {
  const withoutDot = word.replace(TRAILING_PUNCTUATION, "");
  const m = /^(.*?)(?::(\d+(?:-\d+)?))?$/.exec(withoutDot);
  const body = m?.[1] ?? withoutDot;
  if (body === "" || body.includes("://") || !MENTION_PATH.test(body)) return undefined;
  const folder = body.endsWith("/");
  const path = folder ? body.slice(0, -1) : body;
  // `@alice` is a person; a path has a directory part or an extension.
  if (path === "" || (!folder && !path.includes("/") && !/\.[A-Za-z0-9]{1,10}$/.test(path))) return undefined;
  return { path, folder, ...parseLineSpec(m?.[2]) };
}

/**
 * Splits a user's message into text and `@path` mentions. `@` counts only at the start of a word, so an e-mail
 * address stays text, and a word without a directory part or extension (`@alice`) is not a file.
 */
export function mentionSegments(text: string): readonly MentionSegment[] {
  if (!text.includes("@")) return [{ type: "text", text }];
  const out: MentionSegment[] = [];
  let from = 0;
  for (const m of text.matchAll(MENTION)) {
    const word = m[2] ?? "";
    const parsed = mentionOf(word);
    if (!parsed) continue;
    const start = (m.index ?? 0) + (m[1]?.length ?? 0);
    const consumed = word.replace(TRAILING_PUNCTUATION, "");
    const end = start + 1 + consumed.length;
    if (start > from) out.push({ type: "text", text: text.slice(from, start) });
    out.push({ type: "mention", raw: text.slice(start, end), ...parsed });
    from = end;
  }
  if (out.length === 0) return [{ type: "text", text }];
  if (from < text.length) out.push({ type: "text", text: text.slice(from) });
  return out;
}
