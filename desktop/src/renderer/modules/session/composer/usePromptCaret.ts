import { useCallback, useLayoutEffect, useRef, useState } from "react";

export interface PromptCaret {
  /** The caret index in the prompt, or undefined while a range is selected. */
  readonly caret: number | undefined;
  /** For the composer's `onCaretChange`. */
  readonly onCaretChange: (caret: number | undefined) => void;
  /** For the composer's `textareaRef`. */
  readonly textareaRef: React.RefObject<HTMLTextAreaElement | null>;
  /** Puts the caret at `at` once the prompt that holds it has rendered. */
  readonly place: (at: number) => void;
}

/**
 * Where the caret sits in a composer's textarea, which the slash menu needs to find the word at the caret. The
 * textarea reports it on every edit, key, click and selection change; `place` moves it after a pick, which
 * rewrites the prompt and would otherwise leave the caret at the end.
 */
export function usePromptCaret(): PromptCaret {
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const [caret, setCaret] = useState<number | undefined>(0);
  const [pending, setPending] = useState<number | undefined>();

  useLayoutEffect(() => {
    if (pending === undefined) return;
    textareaRef.current?.setSelectionRange(pending, pending);
    setPending(undefined);
  }, [pending]);

  const place = useCallback((at: number) => {
    setCaret(at);
    setPending(at);
  }, []);

  return { caret, onCaretChange: setCaret, textareaRef, place };
}
