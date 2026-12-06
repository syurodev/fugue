import { useIsCodeFenceIncomplete } from "streamdown";
import { CodeBlock, LONG_BLOCK_LINES } from "../../../../kit";
import { useHighlight } from "../highlight/highlightClient";
import { untab } from "./text";

/**
 * A fenced code block: plain text at once, highlighted spans when the worker's tokens arrive. While
 * the fence is still being written it stays plain, so the worker is not asked for every delta.
 */
export function CodeFence({ code, lang }: { readonly code: string; readonly lang: string }) {
  const incomplete = useIsCodeFenceIncomplete();
  const text = untab(code.replace(/\n$/, ""));
  const tokens = useHighlight(text, lang, !incomplete);
  return <CodeBlock code={text} language={lang || "text"} tokens={tokens} maxLines={LONG_BLOCK_LINES} />;
}
