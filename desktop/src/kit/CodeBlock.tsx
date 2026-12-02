import { type ReactNode, useState } from "react";
import { Button } from "./Button";
import {
  CodeBlockActions,
  CodeBlockContent,
  CodeBlockCopyButton,
  CodeBlockHeader,
  CodeBlockLine,
  CodeBlock as CodeBlockShell,
  CodeBlockTitle,
} from "./code-block";

/** A syntax role of the theme (`--syntax-*` tokens); `plain` keeps the block's text colour. */
export type SyntaxRole = "plain" | "keyword" | "string" | "number" | "type" | "function" | "variable" | "operator" | "comment" | "meta" | "invalid";

export interface SyntaxToken {
  readonly text: string;
  readonly role: SyntaxRole;
}

const SYNTAX_CLASS: Record<SyntaxRole, string> = {
  plain: "",
  keyword: "text-syntax-keyword",
  string: "text-syntax-string",
  number: "text-syntax-number",
  type: "text-syntax-type",
  function: "text-syntax-function",
  variable: "text-syntax-variable",
  operator: "text-syntax-operator",
  comment: "text-syntax-comment",
  meta: "text-syntax-meta",
  invalid: "text-syntax-invalid",
};

/** A line's tokens as spans, keyed by the offset where each starts (stable: tokens of a line never reorder). */
function keyedTokens(line: readonly SyntaxToken[]): ReactNode[] {
  let offset = 0;
  return line.map((tok) => {
    const key = offset;
    offset += tok.text.length;
    return (
      <span key={key} className={SYNTAX_CLASS[tok.role]}>
        {tok.text}
      </span>
    );
  });
}

/** Lines with a key made of the offset where each starts: lines never reorder, so the offset identifies them. */
function keyedLines(lines: readonly string[]): { key: number; text: string; index: number }[] {
  let offset = 0;
  return lines.map((text, index) => {
    const key = offset;
    offset += text.length + 1;
    return { key, text, index };
  });
}

export interface CodeBlockProps {
  code: string;
  language?: string;
  filename?: string;
  showLineNumbers?: boolean;
  /** Highlighted tokens per line, same length as `code.split("\n")`; plain text while absent. They come from the Shiki worker. */
  tokens?: readonly (readonly SyntaxToken[])[];
  /** Keeps the block to this many lines with a "Show full output" button. */
  maxLines?: number;
  className?: string;
}

/**
 * The kit's code block: the shadcn code-block shell (header, title, copy, lines) fed with tokens
 * from our own highlighter. The shell never highlights; nothing here runs Shiki on the main thread.
 */
export function CodeBlock({ code, language, filename, showLineNumbers = true, tokens, maxLines, className }: CodeBlockProps) {
  const [expanded, setExpanded] = useState(false);
  const rawLines = code.split("\n");
  const clipped = maxLines !== undefined && !expanded && rawLines.length > maxLines;
  const shown = clipped ? rawLines.slice(0, maxLines) : rawLines;
  // A one-line block has nothing to number.
  const numbered = showLineNumbers && rawLines.length > 1;

  return (
    <CodeBlockShell className={`bg-surface-base ${className ?? ""}`.trim()}>
      <CodeBlockHeader>
        <CodeBlockTitle className="font-mono text-code-small">
          {filename ?? language ?? "text"}
          <span className="kit-tabular ms-md font-sans text-caption font-normal text-fg-muted">
            {rawLines.length} {rawLines.length === 1 ? "line" : "lines"}
          </span>
        </CodeBlockTitle>
        <CodeBlockActions>
          <CodeBlockCopyButton value={code} />
        </CodeBlockActions>
      </CodeBlockHeader>
      <CodeBlockContent lineNumbers={numbered}>
        {keyedLines(shown).map(({ key, text, index }) => {
          const line = tokens?.[index];
          return <CodeBlockLine key={key}>{line?.length ? keyedTokens(line) : text}</CodeBlockLine>;
        })}
      </CodeBlockContent>
      {clipped ? (
        <div className="px-lg pb-md">
          <Button size="xs" variant="ghost" onClick={() => setExpanded(true)}>
            Show full output
          </Button>
        </div>
      ) : null}
    </CodeBlockShell>
  );
}
