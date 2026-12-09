import { type KeyboardEvent, type ReactNode, useMemo, useState } from "react";
import { PromptLibraryPalette, type PromptLibraryTab } from "./PromptLibraryPalette";
import { BUILTIN_SNIPPETS, isHistoryShortcut, loadCustomSnippets, type PromptSnippet, saveCustomSnippets, uniqueRecentPrompts } from "./promptLibraryModel";

export interface UsePromptLibraryInput {
  readonly prompts: readonly string[];
  readonly currentText: string;
  readonly disabled?: boolean;
  readonly onPick: (text: string) => void;
  readonly onCloseFocus?: () => void;
}

export interface UsePromptLibraryResult {
  readonly open: boolean;
  readonly panel: ReactNode;
  readonly onTextKeyDown: (event: KeyboardEvent<HTMLTextAreaElement>) => void;
}

/**
 * Manages the searchable prompt history (`Ctrl+R`) and saved snippets palette for a composer.
 */
export function usePromptLibrary({ prompts, currentText, disabled = false, onPick, onCloseFocus }: UsePromptLibraryInput): UsePromptLibraryResult {
  const [open, setOpen] = useState(false);
  const [tab, setTab] = useState<PromptLibraryTab>("history");
  const [customSnippets, setCustomSnippets] = useState<readonly PromptSnippet[]>(() => loadCustomSnippets());

  const history = useMemo(() => uniqueRecentPrompts(prompts), [prompts]);
  const snippets = useMemo(() => [...customSnippets, ...BUILTIN_SNIPPETS], [customSnippets]);

  const handleSaveSnippet = (title: string, body: string) => {
    const next: PromptSnippet = { id: crypto.randomUUID(), title, body };
    const updated = [next, ...customSnippets];
    setCustomSnippets(updated);
    saveCustomSnippets(updated);
  };

  const handleDeleteSnippet = (id: string) => {
    const updated = customSnippets.filter((s) => s.id !== id);
    setCustomSnippets(updated);
    saveCustomSnippets(updated);
  };

  const onTextKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (disabled) return;
    if (
      isHistoryShortcut({
        key: event.key,
        ctrlKey: event.ctrlKey,
        metaKey: event.metaKey,
        altKey: event.altKey,
        isComposing: event.nativeEvent.isComposing,
        keyCode: event.keyCode,
      })
    ) {
      event.preventDefault();
      setTab(history.length > 0 ? "history" : "snippets");
      setOpen((prev) => !prev);
    }
  };

  const panel =
    open && !disabled ? (
      <PromptLibraryPalette
        tab={tab}
        onTabChange={setTab}
        history={history}
        snippets={snippets}
        currentText={currentText}
        onPick={(picked) => {
          setOpen(false);
          onPick(picked);
        }}
        onSaveSnippet={handleSaveSnippet}
        onDeleteSnippet={handleDeleteSnippet}
        onClose={() => {
          setOpen(false);
          onCloseFocus?.();
        }}
      />
    ) : null;

  return { open: open && !disabled, panel, onTextKeyDown };
}
