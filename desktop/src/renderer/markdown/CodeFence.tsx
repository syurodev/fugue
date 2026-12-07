import { createContext, type ReactNode, useContext } from "react";
import { useIsCodeFenceIncomplete } from "streamdown";
import { CodeBlock, LONG_BLOCK_LINES } from "../../kit";
import { useHighlight } from "./highlight/highlightClient";
import { MarkdownView } from "./MarkdownView";
import { MermaidSvg, useMermaid } from "./MermaidPreview";
import { untab } from "./text";

/** How deep markdown may nest: a message's markdown fence previews as markdown once, and a fence inside that stays code. */
export const MAX_NESTED_DEPTH = 1;

/** The depth of the markdown being drawn: 0 for a message, 1 inside a previewed fence. */
export const MarkdownDepth = createContext(0);

export type MarkdownTrust = "trusted" | "untrusted";

/** How much the markdown being drawn is trusted; a previewed `markdown` fence inherits it. */
export const MarkdownTrustContext = createContext<MarkdownTrust>("trusted");

export type PreviewKind = "markdown" | "mermaid";

/** Which fences draw themselves; markdown stops at `MAX_NESTED_DEPTH`. */
export function previewKind(lang: string, depth: number): PreviewKind | null {
  const name = lang.toLowerCase();
  if (name === "mermaid") return "mermaid";
  if ((name === "markdown" || name === "md") && depth < MAX_NESTED_DEPTH) return "markdown";
  return null;
}

function MermaidFence({ text, tokens, incomplete }: { text: string; tokens: ReturnType<typeof useHighlight>; incomplete: boolean }) {
  const state = useMermaid(text, !incomplete);
  const failed = state.status === "done" && !state.ok;
  // A diagram still being written or drawn shows its source; the preview takes over when it is ready.
  const preview: ReactNode = state.status === "done" && state.ok ? <MermaidSvg svg={state.svg} label="Mermaid diagram" /> : undefined;
  return (
    <CodeBlock
      code={text}
      language="mermaid"
      tokens={tokens}
      maxLines={LONG_BLOCK_LINES}
      preview={preview}
      previewError={failed ? (state as { error: string }).error : undefined}
    />
  );
}

/**
 * A fenced code block: plain text at once, highlighted spans when the worker's tokens arrive. While
 * the fence is still being written it stays plain, so the worker is not asked for every delta.
 * `markdown` and `mermaid` fences also offer a preview (FUG-202).
 */
export function CodeFence({ code, lang }: { readonly code: string; readonly lang: string }) {
  const incomplete = useIsCodeFenceIncomplete();
  const depth = useContext(MarkdownDepth);
  const trust = useContext(MarkdownTrustContext);
  const text = untab(code.replace(/\n$/, ""));
  const tokens = useHighlight(text, lang, !incomplete);
  const kind = previewKind(lang, depth);
  if (kind === "mermaid") return <MermaidFence text={text} tokens={tokens} incomplete={incomplete} />;
  const preview = kind === "markdown" && !incomplete ? <MarkdownView text={text} trust={trust} depth={depth + 1} /> : undefined;
  return <CodeBlock code={text} language={lang || "text"} tokens={tokens} maxLines={LONG_BLOCK_LINES} preview={preview} />;
}
