import { Bookmark, History, Plus, Search, X } from "lucide-react";
import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import { cn } from "../../../../kit";
import { defaultSnippetTitle, filterHistory, filterSnippets, type PromptSnippet } from "./promptLibraryModel";

export type PromptLibraryTab = "history" | "snippets";

export interface PromptLibraryPaletteProps {
  readonly tab: PromptLibraryTab;
  readonly onTabChange: (tab: PromptLibraryTab) => void;
  readonly history: readonly string[];
  readonly snippets: readonly PromptSnippet[];
  readonly currentText: string;
  readonly onPick: (text: string) => void;
  readonly onSaveSnippet: (title: string, body: string) => void;
  readonly onDeleteSnippet: (id: string) => void;
  readonly onClose: () => void;
}

/**
 * Floating searchable prompt history (`Ctrl+R`) and saved snippets palette anchored above the composer.
 * All prompt strings and snippet titles/bodies are rendered as plain text.
 */
export function PromptLibraryPalette({
  tab,
  onTabChange,
  history,
  snippets,
  currentText,
  onPick,
  onSaveSnippet,
  onDeleteSnippet,
  onClose,
}: PromptLibraryPaletteProps) {
  const [query, setQuery] = useState("");
  const [activeIndex, setActiveIndex] = useState(0);
  const [savingTitle, setSavingTitle] = useState<string | null>(null);
  const isSaving = savingTitle !== null;
  const searchInputRef = useRef<HTMLInputElement | null>(null);
  const titleInputRef = useRef<HTMLInputElement | null>(null);

  useEffect(() => {
    searchInputRef.current?.focus();
  }, []);

  useEffect(() => {
    if (isSaving) titleInputRef.current?.focus();
  }, [isSaving]);

  const filteredHistory = filterHistory(history, query);
  const filteredSnippets = filterSnippets(snippets, query);
  const count = tab === "history" ? filteredHistory.length : filteredSnippets.length;
  const clampedActive = count === 0 ? -1 : Math.min(activeIndex, count - 1);

  const pickActive = () => {
    if (clampedActive < 0) return;
    if (tab === "history") {
      const picked = filteredHistory[clampedActive];
      if (picked !== undefined) onPick(picked);
      return;
    }
    const snippet = filteredSnippets[clampedActive];
    if (snippet) onPick(snippet.body);
  };

  const handleSearchKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.nativeEvent.isComposing || event.keyCode === 229) return;
    if (event.key === "Escape") {
      event.preventDefault();
      onClose();
      return;
    }
    if (event.key === "ArrowDown") {
      event.preventDefault();
      if (count > 0) setActiveIndex((clampedActive + 1) % count);
      return;
    }
    if (event.key === "ArrowUp") {
      event.preventDefault();
      if (count > 0) setActiveIndex((clampedActive - 1 + count) % count);
      return;
    }
    if (event.key === "Enter") {
      event.preventDefault();
      pickActive();
    }
  };

  const commitSave = () => {
    if (savingTitle === null) return;
    const title = savingTitle.trim() || defaultSnippetTitle(currentText);
    if (currentText.trim() !== "") {
      onSaveSnippet(title, currentText);
    }
    setSavingTitle(null);
  };

  return (
    <div
      data-part="prompt-library"
      role="dialog"
      aria-label="Prompt history and snippets"
      className="absolute inset-x-0 bottom-full mb-xs flex max-h-[min(360px,55vh)] flex-col overflow-hidden rounded-xl border border-border-subtle bg-surface-raised shadow-float"
    >
      <div className="flex items-center gap-xs border-b border-border-subtle px-sm py-xs">
        <button
          type="button"
          onClick={() => {
            onTabChange("history");
            setActiveIndex(0);
          }}
          className={cn(
            "kit-focus-ring inline-flex cursor-pointer items-center gap-1.5 rounded-md px-sm py-1 text-small font-medium",
            tab === "history" ? "bg-selected-wash text-fg" : "text-fg-muted hover:bg-hover-wash hover:text-fg",
          )}
        >
          <History className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />
          <span>History ({history.length})</span>
        </button>
        <button
          type="button"
          onClick={() => {
            onTabChange("snippets");
            setActiveIndex(0);
          }}
          className={cn(
            "kit-focus-ring inline-flex cursor-pointer items-center gap-1.5 rounded-md px-sm py-1 text-small font-medium",
            tab === "snippets" ? "bg-selected-wash text-fg" : "text-fg-muted hover:bg-hover-wash hover:text-fg",
          )}
        >
          <Bookmark className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />
          <span>Snippets ({snippets.length})</span>
        </button>
        <button
          type="button"
          aria-label="Close prompt library"
          title="Close (Esc)"
          onClick={onClose}
          className="kit-focus-ring ml-auto inline-flex size-6 cursor-pointer items-center justify-center rounded-md text-icon-muted hover:bg-hover-wash hover:text-fg"
        >
          <X className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />
        </button>
      </div>

      <div className="flex items-center gap-sm border-b border-border-subtle px-md py-xs">
        <Search className="size-[var(--icon-xs)] shrink-0 text-icon-muted" strokeWidth={1.5} aria-hidden />
        <input
          ref={searchInputRef}
          type="text"
          value={query}
          onChange={(event) => {
            setQuery(event.target.value);
            setActiveIndex(0);
          }}
          onKeyDown={handleSearchKeyDown}
          placeholder={tab === "history" ? "Search history…" : "Search snippets…"}
          aria-label={tab === "history" ? "Search history" : "Search snippets"}
          className="min-w-0 flex-1 bg-transparent text-small text-fg outline-none placeholder:text-placeholder"
        />
        {tab === "snippets" && currentText.trim() !== "" && savingTitle === null ? (
          <button
            type="button"
            onClick={() => setSavingTitle(defaultSnippetTitle(currentText))}
            className="kit-focus-ring inline-flex shrink-0 cursor-pointer items-center gap-1 rounded-md border border-border-subtle bg-surface-base px-sm py-0.5 text-micro font-medium text-fg hover:bg-hover-wash"
          >
            <Plus className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />
            <span>Save draft</span>
          </button>
        ) : null}
      </div>

      {tab === "snippets" && savingTitle !== null ? (
        <div className="flex items-center gap-xs border-b border-border-subtle bg-surface-base px-md py-xs">
          <input
            ref={titleInputRef}
            type="text"
            value={savingTitle}
            onChange={(event) => setSavingTitle(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault();
                commitSave();
              } else if (event.key === "Escape") {
                event.preventDefault();
                setSavingTitle(null);
              }
            }}
            placeholder="Snippet title"
            aria-label="Snippet title"
            className="min-w-0 flex-1 rounded-md border border-border-subtle bg-surface-raised px-sm py-1 text-small text-fg outline-none focus-visible:border-focus-border"
          />
          <button
            type="button"
            onClick={commitSave}
            className="kit-focus-ring cursor-pointer rounded-md bg-action px-sm py-1 text-micro font-medium text-action-fg hover:bg-action-hover"
          >
            Save
          </button>
          <button
            type="button"
            onClick={() => setSavingTitle(null)}
            className="kit-focus-ring cursor-pointer rounded-md px-sm py-1 text-micro text-fg-muted hover:bg-hover-wash hover:text-fg"
          >
            Cancel
          </button>
        </div>
      ) : null}

      <div className="flex-1 overflow-y-auto overscroll-contain p-xs" role="listbox" aria-label="Prompt library items">
        {count === 0 ? (
          <div className="px-md py-md text-center text-small text-fg-muted select-none">
            {tab === "history" ? "No matching prompts in history" : "No matching snippets"}
          </div>
        ) : tab === "history" ? (
          filteredHistory.map((item, idx) => (
            <button
              key={item}
              type="button"
              role="option"
              aria-selected={idx === clampedActive}
              onMouseMove={() => setActiveIndex(idx)}
              onClick={() => onPick(item)}
              className={cn(
                "flex w-full cursor-pointer items-center justify-between gap-md rounded-md px-md py-xs text-left text-small text-fg",
                idx === clampedActive ? "bg-hover-wash" : "hover:bg-hover-wash/60",
              )}
            >
              <span className="line-clamp-2 min-w-0 flex-1 font-mono text-code-small">{item}</span>
              {idx === clampedActive ? <span className="shrink-0 text-micro text-fg-muted">Enter</span> : null}
            </button>
          ))
        ) : (
          filteredSnippets.map((snippet, idx) => (
            <div
              key={snippet.id}
              role="option"
              tabIndex={-1}
              aria-selected={idx === clampedActive}
              onMouseMove={() => setActiveIndex(idx)}
              className={cn("flex w-full items-center gap-xs rounded-md px-md py-xs", idx === clampedActive ? "bg-hover-wash" : "hover:bg-hover-wash/60")}
            >
              <button type="button" onClick={() => onPick(snippet.body)} className="flex min-w-0 flex-1 cursor-pointer flex-col items-start text-left">
                <span className="truncate text-small font-medium text-fg">{snippet.title}</span>
                <span className="line-clamp-1 w-full font-mono text-micro text-fg-muted">{snippet.body}</span>
              </button>
              {!snippet.builtin ? (
                <button
                  type="button"
                  aria-label={`Delete snippet ${snippet.title}`}
                  title="Delete snippet"
                  onClick={() => onDeleteSnippet(snippet.id)}
                  className="kit-focus-ring inline-flex shrink-0 cursor-pointer items-center rounded p-1 text-icon-muted hover:text-fg"
                >
                  <X className="size-[var(--icon-xs)]" strokeWidth={1.5} aria-hidden />
                </button>
              ) : null}
            </div>
          ))
        )}
      </div>
    </div>
  );
}
