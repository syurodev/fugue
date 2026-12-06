import { WrapText } from "lucide-react";
import { type ReactNode, useState } from "react";
import type { AnsiColor } from "./ansi";
import { Button } from "./Button";
import { cn } from "./cn";
import {
  CodeBlockActions,
  CodeBlockContent,
  CodeBlockCopyButton,
  CodeBlockHeader,
  CodeBlockLine,
  CodeBlock as CodeBlockShell,
  CodeBlockTitle,
} from "./code-block";
import { clipLines, foldLabel } from "./codeBlockModel";
import { IconButton } from "./IconButton";

/** A syntax role of the theme (`--syntax-*` tokens); `plain` keeps the block's text colour. */
export type SyntaxRole = "plain" | "keyword" | "string" | "number" | "type" | "function" | "variable" | "operator" | "comment" | "meta" | "invalid";

export interface SyntaxToken {
  readonly text: string;
  readonly role: SyntaxRole;
  /** Terminal output (FUG-201): the ANSI hue and intensity of the span, drawn with theme tokens. */
  readonly ansi?: { readonly color?: AnsiColor; readonly bold?: boolean; readonly dim?: boolean };
}

const ANSI_CLASS: Record<AnsiColor, string> = {
  black: "text-fg-subtle",
  red: "text-palette-red",
  green: "text-palette-green",
  yellow: "text-palette-yellow",
  blue: "text-palette-blue",
  magenta: "text-palette-violet",
  cyan: "text-palette-teal",
  white: "text-fg",
};

function tokenClass(tok: SyntaxToken): string {
  return cn(SYNTAX_CLASS[tok.role], tok.ansi?.color && ANSI_CLASS[tok.ansi.color], tok.ansi?.bold && "font-semibold", tok.ansi?.dim && "opacity-70");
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
      <span key={key} className={tokenClass(tok) || undefined}>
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
  /** Folds the block to this many lines with a toggle that expands it and folds it back. */
  maxLines?: number;
  /** Starts with long lines wrapped; the reader can toggle it. */
  defaultWrap?: boolean;
  className?: string;
}

/**
 * The kit's code block: the shadcn code-block shell (header, title, copy, lines) fed with tokens
 * from our own highlighter. The shell never highlights; nothing here runs Shiki on the main thread.
 */
export function CodeBlock({ code, language, filename, showLineNumbers = true, tokens, maxLines, defaultWrap = false, className }: CodeBlockProps) {
  const [expanded, setExpanded] = useState(false);
  const [wrap, setWrap] = useState(defaultWrap);
  const rawLines = code.split("\n");
  const clip = clipLines(rawLines.length, maxLines, expanded);
  const shown = rawLines.slice(0, clip.shown);
  // A one-line block has nothing to number.
  const numbered = showLineNumbers && rawLines.length > 1;

  return (
    <CodeBlockShell className={cn("bg-surface-base", className)}>
      <CodeBlockHeader>
        <CodeBlockTitle className="font-mono text-code-small">
          {filename ?? language ?? "text"}
          <span className="kit-tabular ms-md font-sans text-caption font-normal text-fg-muted">
            {rawLines.length} {rawLines.length === 1 ? "line" : "lines"}
          </span>
        </CodeBlockTitle>
        <CodeBlockActions>
          <IconButton
            size="xs"
            label={wrap ? "Do not wrap lines" : "Wrap lines"}
            toggled={wrap}
            onClick={() => setWrap((on) => !on)}
            icon={<WrapText className="size-3.5" strokeWidth={1.5} aria-hidden />}
          />
          <CodeBlockCopyButton value={code} />
        </CodeBlockActions>
      </CodeBlockHeader>
      <CodeBlockContent lineNumbers={numbered} wrap={wrap}>
        {keyedLines(shown).map(({ key, text, index }) => {
          const line = tokens?.[index];
          return <CodeBlockLine key={key}>{line?.length ? keyedTokens(line) : text}</CodeBlockLine>;
        })}
      </CodeBlockContent>
      {clip.collapsible ? (
        <div className="px-lg pb-md">
          <Button size="xs" variant="ghost" aria-expanded={expanded} onClick={() => setExpanded((open) => !open)}>
            {foldLabel(clip, expanded)}
          </Button>
        </div>
      ) : null}
    </CodeBlockShell>
  );
}
