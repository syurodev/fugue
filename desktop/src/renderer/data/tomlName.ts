// The workspace rename (FUG-148, DA-E20): the new name goes through the raw
// config, as a one-line edit that is checked before it is used. Port of
// PatchConfigName in pkg/client/workspace_config.go. The patch changes the
// top-level `name` line only; it is refused, never half-applied, when that
// cannot be guaranteed. The host still strict-decodes whatever is posted.

import { WorkspaceFailure } from "./workspaceTypes";

const NAME_PATCH_MESSAGE = "The workspace name patch would change more than the name";

function refuse(reason: string): never {
  throw new WorkspaceFailure("name_patch", `${NAME_PATCH_MESSAGE}: ${reason}`);
}

/** The name must not be blank and carry no control characters, as the host requires. */
export function checkWorkspaceName(name: string): string | null {
  if (name.trim() === "") return "The workspace name cannot be empty";
  for (const ch of name) {
    const code = ch.codePointAt(0) ?? 0;
    if (code < 0x20 || code === 0x7f) return "The workspace name carries control characters";
  }
  return null;
}

/** A single-line TOML basic string. */
export function quoteTomlString(value: string): string {
  return `"${value.replaceAll("\\", "\\\\").replaceAll('"', '\\"')}"`;
}

/** The part of a line before a `#` that is not inside a single-line string. */
function stripComment(line: string): string {
  let quote: string | null = null;
  for (let i = 0; i < line.length; i++) {
    const ch = line.charAt(i);
    if (quote) {
      if (ch === "\\" && quote === '"') i++;
      else if (ch === quote) quote = null;
    } else if (ch === '"' || ch === "'") quote = ch;
    else if (ch === "#") return line.slice(0, i);
  }
  return line;
}

/** Triple quotes in the code part of a line, ignoring a trailing comment. */
function tripleQuoteCount(line: string): number {
  return stripComment(line).match(/"""|'''/g)?.length ?? 0;
}

/** Whether a top-level key line starts with the bare key `name` followed by `=`. */
function isNameKey(trimmed: string): boolean {
  if (!trimmed.startsWith("name")) return false;
  return trimmed.slice(4).trimStart().startsWith("=");
}

/** A quoted or dotted spelling of the key the plain line edit would not find. */
function isOtherSpellingOfName(trimmed: string): boolean {
  return /^["']name["']\s*[=.]/.test(trimmed) || /^name\s*\./.test(trimmed);
}

/**
 * Returns `rawToml` with its top-level `name` set to `name`; a file without the
 * key gains it as the first line. Every other line stays byte for byte.
 */
export function patchConfigName(rawToml: string, name: string): string {
  const problem = checkWorkspaceName(name);
  if (problem) throw new WorkspaceFailure("failed", problem);
  const crlf = rawToml.split("\r\n").length - 1;
  const lf = rawToml.split("\n").length - 1;
  if (crlf > 0 && crlf !== lf) refuse("the file mixes CRLF and LF line endings");
  const eol = crlf > 0 ? "\r\n" : "\n";
  const lines = rawToml.split(eol);
  const encoded = `name = ${quoteTomlString(name)}`;
  let found = -1;
  let inString = false;
  for (const [i, line] of lines.entries()) {
    if (inString) {
      if (tripleQuoteCount(line) % 2 === 1) inString = false;
      continue;
    }
    const trimmed = line.trim();
    if (trimmed === "" || trimmed.startsWith("#")) continue;
    if (trimmed.startsWith("[")) break;
    if (isOtherSpellingOfName(trimmed)) refuse("the key is written in a form the edit does not touch");
    if (isNameKey(trimmed)) {
      if (found >= 0) refuse("the file has two name keys");
      if (tripleQuoteCount(line) > 0) refuse("the name is a multi-line string");
      found = i;
      continue;
    }
    // A multi-line string opened by another key: its lines are not keys.
    if (tripleQuoteCount(line) % 2 === 1) inString = true;
  }
  const patched = found >= 0 ? lines.map((line, i) => (i === found ? encoded : line)) : [encoded, ...lines];
  verifyOnlyNameChanged(lines, patched, found);
  return patched.join(eol);
}

/** Every line but the edited one is the line it was; the edit is the one new `name` line. */
function verifyOnlyNameChanged(before: readonly string[], after: readonly string[], found: number): void {
  const expectedLength = found >= 0 ? before.length : before.length + 1;
  if (after.length !== expectedLength) refuse("the line count changed");
  const kept = found >= 0 ? after.filter((_, i) => i !== found) : after.slice(1);
  const rest = found >= 0 ? before.filter((_, i) => i !== found) : before;
  if (kept.length !== rest.length || kept.some((line, i) => line !== rest[i])) refuse("another line changed");
}
