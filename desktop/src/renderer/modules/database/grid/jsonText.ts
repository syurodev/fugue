// A JSON value laid out for reading (FUG-292). The server's number text is kept exactly (a 64-bit integer or a long decimal would lose digits
// through JSON.parse and JSON.stringify), so this re-indents the text itself after JSON.parse has proved it is valid.

const INDENT = "  ";

/** `text` re-indented, or null when it is not valid JSON. */
export function prettyJson(text: string): string | null {
  try {
    JSON.parse(text);
  } catch {
    return null;
  }
  let out = "";
  let depth = 0;
  let inString = false;
  const nl = () => `\n${INDENT.repeat(depth)}`;
  for (let i = 0; i < text.length; i++) {
    const ch = text.charAt(i);
    if (inString) {
      out += ch;
      if (ch === "\\") out += text.charAt(++i);
      else if (ch === '"') inString = false;
      continue;
    }
    switch (ch) {
      case '"':
        inString = true;
        out += ch;
        break;
      case "{":
      case "[": {
        // An empty object or array stays on one line.
        const next = text.slice(i + 1).search(/\S/);
        const close = next >= 0 ? text.charAt(i + 1 + next) : "";
        if (close === (ch === "{" ? "}" : "]")) {
          out += ch + close;
          i += 1 + next;
        } else {
          depth++;
          out += ch + nl();
        }
        break;
      }
      case "}":
      case "]":
        depth--;
        out += nl() + ch;
        break;
      case ",":
        out += `,${nl()}`;
        break;
      case ":":
        out += ": ";
        break;
      case " ":
      case "\t":
      case "\n":
      case "\r":
        break;
      default:
        out += ch;
    }
  }
  return out;
}
