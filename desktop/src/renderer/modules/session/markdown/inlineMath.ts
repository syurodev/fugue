// `$...$` math with the rule of Pandoc, so prices and variables stay text: the opening `$` is not followed by a space
// or digit, the closing `$` is not preceded by a space and not followed by a digit or word character, and a text that
// holds an escaped `\$` is left alone. `remark-math` runs with its single-dollar form off; `$$` still goes through it.

interface MathNode {
  type: string;
  value?: string;
  children?: MathNode[];
  position?: { start: { offset?: number }; end: { offset?: number } };
  data?: Record<string, unknown>;
}

const INLINE = /(?<![\\$\w])\$(?![\s\d$])((?:[^$\\\n]|\\.)*?[^\s$\\])\$(?![\d\w$])/g;

function mathNode(value: string): MathNode {
  return {
    type: "inlineMath",
    value,
    data: { hName: "code", hProperties: { className: ["language-math", "math-inline"] }, hChildren: [{ type: "text", value }] },
  };
}

/** Splits a text value around inline math; null when it holds none. */
export function splitInlineMath(text: string): MathNode[] | null {
  const out: MathNode[] = [];
  let last = 0;
  for (const match of text.matchAll(INLINE)) {
    const [whole, body] = match;
    if (body === undefined) continue;
    if (match.index > last) out.push({ type: "text", value: text.slice(last, match.index) });
    out.push(mathNode(body));
    last = match.index + whole.length;
  }
  if (out.length === 0) return null;
  if (last < text.length) out.push({ type: "text", value: text.slice(last) });
  return out;
}

function walk(node: MathNode, source: string): void {
  if (!node.children) return;
  const next: MathNode[] = [];
  for (const child of node.children) {
    const start = child.position?.start.offset;
    const end = child.position?.end.offset;
    // An escaped dollar loses its backslash in the tree, so the source decides.
    const escaped = start !== undefined && end !== undefined && source.slice(start, end).includes("\\$");
    const parts = child.type === "text" && typeof child.value === "string" && !escaped ? splitInlineMath(child.value) : null;
    if (parts) next.push(...parts);
    else {
      walk(child, source);
      next.push(child);
    }
  }
  node.children = next;
}

/** Remark step for `$...$`; inline code and code fences are not text nodes, so they never match. */
export const remarkInlineMath = () => (tree: MathNode, file: { value?: unknown }) => walk(tree, typeof file.value === "string" ? file.value : "");
