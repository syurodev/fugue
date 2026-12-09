export type InlineFormatKind = "bold" | "italic" | "code" | "codeblock" | "link" | "list";

export interface TextEditResult {
  readonly value: string;
  readonly selectionStart: number;
  readonly selectionEnd: number;
}

const ORDERED_LIST_RE = /^(\s*)(\d+)\.\s+(.*)$/;
const UNORDERED_LIST_RE = /^(\s*)([-*])\s+(.*)$/;
const ORDERED_LINE_PREFIX_RE = /^\s*\d+\.\s+/;

/**
 * Continues an active numbered (`1. `) or bullet (`- `, `* `) list on Shift+Enter,
 * or exits the list by clearing the empty marker when pressing Shift+Enter on an empty list item.
 */
export function continueListOnNewline(value: string, selectionStart: number, selectionEnd: number): TextEditResult | undefined {
  if (selectionStart !== selectionEnd) return undefined;
  const lineStart = value.lastIndexOf("\n", Math.max(0, selectionStart - 1)) + 1;
  const nextNewline = value.indexOf("\n", selectionStart);
  const lineEnd = nextNewline === -1 ? value.length : nextNewline;
  const beforeCaret = value.slice(lineStart, selectionStart);
  const afterCaret = value.slice(selectionStart, lineEnd);

  const ordered = ORDERED_LIST_RE.exec(beforeCaret);
  if (ordered) {
    const [, indent, num, itemText] = ordered;
    if (itemText === "" && afterCaret === "") {
      const nextValue = value.slice(0, lineStart) + value.slice(selectionStart);
      return { value: nextValue, selectionStart: lineStart, selectionEnd: lineStart };
    }
    const insertion = `\n${indent}${Number(num) + 1}. `;
    const nextValue = value.slice(0, selectionStart) + insertion + value.slice(selectionStart);
    const caret = selectionStart + insertion.length;
    return { value: nextValue, selectionStart: caret, selectionEnd: caret };
  }

  const unordered = UNORDERED_LIST_RE.exec(beforeCaret);
  if (unordered) {
    const [, indent, bullet, itemText] = unordered;
    if (itemText === "" && afterCaret === "") {
      const nextValue = value.slice(0, lineStart) + value.slice(selectionStart);
      return { value: nextValue, selectionStart: lineStart, selectionEnd: lineStart };
    }
    const insertion = `\n${indent}${bullet} `;
    const nextValue = value.slice(0, selectionStart) + insertion + value.slice(selectionStart);
    const caret = selectionStart + insertion.length;
    return { value: nextValue, selectionStart: caret, selectionEnd: caret };
  }

  return undefined;
}

function toggleWrap(value: string, start: number, end: number, marker: string): TextEditResult {
  const selected = value.slice(start, end);
  const mLen = marker.length;
  const hasOuter = start >= mLen && value.slice(start - mLen, start) === marker && value.slice(end, end + mLen) === marker;

  if (hasOuter) {
    const nextValue = value.slice(0, start - mLen) + selected + value.slice(end + mLen);
    return { value: nextValue, selectionStart: start - mLen, selectionEnd: end - mLen };
  }

  if (selected.length >= mLen * 2 && selected.startsWith(marker) && selected.endsWith(marker)) {
    const inner = selected.slice(mLen, selected.length - mLen);
    const nextValue = value.slice(0, start) + inner + value.slice(end);
    return { value: nextValue, selectionStart: start, selectionEnd: start + inner.length };
  }

  const wrapped = `${marker}${selected}${marker}`;
  const nextValue = value.slice(0, start) + wrapped + value.slice(end);
  return { value: nextValue, selectionStart: start + mLen, selectionEnd: end + mLen };
}

function wrapCodeBlock(value: string, start: number, end: number): TextEditResult {
  const selected = value.slice(start, end);
  const needsLeadingNewline = start > 0 && value[start - 1] !== "\n";
  const needsTrailingNewline = end < value.length && value[end] !== "\n";
  const prefix = `${needsLeadingNewline ? "\n" : ""}\`\`\`\n`;
  const suffix = `\n\`\`\`${needsTrailingNewline ? "\n" : ""}`;
  const nextValue = value.slice(0, start) + prefix + selected + suffix + value.slice(end);
  const nextStart = start + prefix.length;
  return { value: nextValue, selectionStart: nextStart, selectionEnd: nextStart + selected.length };
}

function toggleNumberedList(value: string, start: number, end: number): TextEditResult {
  const selected = value.slice(start, end);
  const lines = selected.split("\n");
  const nonEmpty = lines.filter((line) => line.trim() !== "");
  const allNumbered = nonEmpty.length > 0 && nonEmpty.every((line) => ORDERED_LINE_PREFIX_RE.test(line));

  let index = 1;
  const transformed = lines.map((line) => {
    if (allNumbered) return line.replace(ORDERED_LINE_PREFIX_RE, "");
    if (line.trim() === "") return line;
    const next = `${index}. ${line.replace(ORDERED_LINE_PREFIX_RE, "")}`;
    index += 1;
    return next;
  });

  const replacement = transformed.join("\n");
  const nextValue = value.slice(0, start) + replacement + value.slice(end);
  return { value: nextValue, selectionStart: start, selectionEnd: start + replacement.length };
}

export const LONG_PASTE_MIN_CHARS = 2000;
export const LONG_PASTE_MIN_LINES = 25;

/** Returns true when pasted plain text is long enough to be attached as a `.txt` chip instead of flooding the composer. */
export function shouldConvertLongPasteToFile(text: string): boolean {
  if (text.length >= LONG_PASTE_MIN_CHARS) return true;
  return text.split("\n").length >= LONG_PASTE_MIN_LINES;
}

/** Creates a uniquely named plain-text `File` for a long pasted snippet. */
export function createLongPasteFile(text: string, existingNames: readonly string[] = []): File {
  const taken = new Set(existingNames.map((n) => n.toLowerCase()));
  let name = "pasted-snippet.txt";
  let index = 2;
  while (taken.has(name)) {
    name = `pasted-snippet-${index}.txt`;
    index += 1;
  }
  return new File([text], name, { type: "text/plain" });
}

/** Applies inline markdown formatting or numbered-list conversion to the current selection. */
export function applyInlineFormat(value: string, start: number, end: number, kind: InlineFormatKind): TextEditResult {
  const [s, e] = start <= end ? [start, end] : [end, start];
  switch (kind) {
    case "bold":
      return toggleWrap(value, s, e, "**");
    case "italic":
      return toggleWrap(value, s, e, "*");
    case "code":
      return value.slice(s, e).includes("\n") ? wrapCodeBlock(value, s, e) : toggleWrap(value, s, e, "`");
    case "codeblock":
      return wrapCodeBlock(value, s, e);
    case "link": {
      const selected = value.slice(s, e);
      const formatted = `[${selected}](url)`;
      const nextValue = value.slice(0, s) + formatted + value.slice(e);
      const urlStart = s + selected.length + 3;
      return { value: nextValue, selectionStart: urlStart, selectionEnd: urlStart + 3 };
    }
    case "list":
      return toggleNumberedList(value, s, e);
  }
}
