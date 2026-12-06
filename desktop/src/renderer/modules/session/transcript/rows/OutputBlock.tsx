import { type ReactNode, useState } from "react";
import { CodeBlock, LONG_BLOCK_LINES } from "../../../../../kit";
import { type TranscriptItemVM, useTranscriptItemDetail } from "../../../../data";
import { useHighlight } from "../../highlight/highlightClient";
import { grammarFor } from "../../highlight/languages";
import { useSessionContext } from "../SessionContext";
import { prepareOutput } from "./outputModel";

export const OUTPUT_MAX_LINES = LONG_BLOCK_LINES;

/** A code, terminal or output block with the shared header; ANSI colours kept, else highlighted when its format is known. */
export function OutputBlock({ code, label, language }: { readonly code: string; readonly label: string; readonly language: string }) {
  const { text, ansiTokens } = prepareOutput(code);
  const known = ansiTokens === undefined && grammarFor(language) !== undefined;
  const highlighted = useHighlight(text, language, known);
  return <CodeBlock filename={label} language={language} code={text} tokens={ansiTokens ?? highlighted} showLineNumbers={false} maxLines={OUTPUT_MAX_LINES} />;
}

/**
 * The host cut this item's text: `text` is the full text once it was asked for,
 * and `offer` is the button that asks (null when nothing was cut or it is loaded).
 */
export function useFullText(item: TranscriptItemVM): { text: string | undefined; offer: ReactNode } {
  const { sessionId } = useSessionContext();
  const [wanted, setWanted] = useState(false);
  const { detail, isLoading, error } = useTranscriptItemDetail(sessionId, item, wanted && !item.provisional && item.view.truncated);
  if (item.provisional || !item.view.truncated || detail) return { text: detail?.view.text, offer: null };
  return {
    text: undefined,
    offer: (
      <div className="flex items-center gap-sm text-small text-fg-muted">
        <span>Showing the first part ({item.view.omittedBytes.toLocaleString("en-US")} bytes cut).</span>
        <button type="button" disabled={isLoading} onClick={() => setWanted(true)} className="kit-focus-ring cursor-pointer rounded-xs text-action underline">
          {isLoading ? "Loading…" : "Show full output"}
        </button>
        {error ? <span className="text-status-danger">Could not load it.</span> : null}
      </div>
    ),
  };
}
