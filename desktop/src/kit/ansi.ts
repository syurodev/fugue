// ANSI SGR parsing for terminal output (FUG-201). Pure and total: any string in, plain text lines out.
// Only the Select Graphic Rendition subset that carries meaning in a monochrome UI is kept: the eight
// foreground hues (normal and bright), bold, dim and reset. Everything else (backgrounds, 256-colour and
// truecolour, cursor moves, OSC titles, stray ESC bytes) is consumed and dropped, never shown as text.

export type AnsiColor = "black" | "red" | "green" | "yellow" | "blue" | "magenta" | "cyan" | "white";

export interface AnsiStyle {
  readonly color?: AnsiColor;
  readonly bold?: boolean;
  readonly dim?: boolean;
}

export interface AnsiSpan extends AnsiStyle {
  readonly text: string;
}

const ESC = "\u001b";
const BEL = "\u0007";

const COLORS: readonly AnsiColor[] = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];

/** True when the text holds an escape byte, so plain output skips the parser. */
export function hasAnsi(text: string): boolean {
  return text.includes(ESC);
}

const isParamByte = (c: string) => c >= "0" && c <= "?";
const isIntermediateByte = (c: string) => c >= " " && c <= "/";
const isFinalByte = (c: string) => c >= "@" && c <= "~";

/** Applies one SGR parameter list to a style. Unknown codes leave it unchanged; extended colours are skipped whole. */
export function applySgr(style: AnsiStyle, params: string): AnsiStyle {
  const codes = params === "" ? ["0"] : params.split(";");
  let next: { color?: AnsiColor; bold?: boolean; dim?: boolean } = { ...style };
  for (let i = 0; i < codes.length; i++) {
    const raw = codes[i] ?? "";
    // The colon sub-parameter form (38:2::r:g:b) is not supported: ignore the whole code.
    if (raw.includes(":")) continue;
    const code = raw === "" ? 0 : Number(raw);
    if (!Number.isInteger(code)) continue;
    if (code === 0) next = {};
    else if (code === 1) next.bold = true;
    else if (code === 2) next.dim = true;
    else if (code === 22) {
      next.bold = undefined;
      next.dim = undefined;
    } else if (code >= 30 && code <= 37) next.color = COLORS[code - 30];
    else if (code >= 90 && code <= 97) next.color = code === 90 ? "black" : COLORS[code - 90];
    else if (code === 39) next.color = undefined;
    else if (code === 38 || code === 48 || code === 58) {
      // 38;5;n takes one more parameter, 38;2;r;g;b takes three: skip them so they are not read as codes.
      const mode = codes[i + 1];
      i += mode === "5" ? 2 : mode === "2" ? 4 : 1;
    }
  }
  return compact(next);
}

function compact(style: AnsiStyle): AnsiStyle {
  const out: { color?: AnsiColor; bold?: boolean; dim?: boolean } = {};
  if (style.color) out.color = style.color;
  if (style.bold) out.bold = true;
  if (style.dim) out.dim = true;
  return out;
}

/** Splits text into lines of styled spans; escape sequences never reach the output. */
export function parseAnsi(input: string): AnsiSpan[][] {
  const lines: AnsiSpan[][] = [[]];
  let style: AnsiStyle = {};
  let buffer = "";
  const flush = () => {
    if (buffer === "") return;
    lines[lines.length - 1]?.push({ text: buffer, ...style });
    buffer = "";
  };

  let i = 0;
  while (i < input.length) {
    const c = input.charAt(i);
    if (c === "\n") {
      flush();
      lines.push([]);
      i++;
    } else if (c === "\r") {
      i++;
    } else if (c !== ESC) {
      buffer += c;
      i++;
    } else if (input.charAt(i + 1) === "[") {
      // CSI: parameters, intermediates, one final byte. A sequence cut short by a newline or the end is dropped.
      let j = i + 2;
      while (j < input.length && isParamByte(input.charAt(j))) j++;
      const params = input.slice(i + 2, j);
      while (j < input.length && isIntermediateByte(input.charAt(j))) j++;
      const final = input.charAt(j);
      if (j < input.length && isFinalByte(final)) {
        if (final === "m") {
          flush();
          style = applySgr(style, params);
        }
        i = j + 1;
      } else {
        i = j;
      }
    } else if (input.charAt(i + 1) === "]") {
      // OSC (window title, hyperlinks): ends at BEL or ESC \; unterminated, it ends at the line.
      let j = i + 2;
      while (j < input.length && input.charAt(j) !== BEL && input.charAt(j) !== "\n" && !(input.charAt(j) === ESC && input.charAt(j + 1) === "\\")) j++;
      i = input.charAt(j) === ESC ? j + 2 : input.charAt(j) === BEL ? j + 1 : j;
    } else {
      // A two-byte escape (ESC c, ESC 7) or a lone ESC at the end.
      i += i + 1 < input.length && input.charAt(i + 1) !== "\n" ? 2 : 1;
    }
  }
  flush();
  return lines;
}

/** The text with every escape sequence removed: what the copy button puts on the clipboard. */
export function stripAnsi(input: string): string {
  return parseAnsi(input)
    .map((line) => line.map((span) => span.text).join(""))
    .join("\n");
}
