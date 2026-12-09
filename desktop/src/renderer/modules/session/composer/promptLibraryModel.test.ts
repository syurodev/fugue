import { describe, expect, it } from "vitest";
import {
  BUILTIN_SNIPPETS,
  defaultSnippetTitle,
  filterHistory,
  filterSnippets,
  isHistoryShortcut,
  loadCustomSnippets,
  MAX_CUSTOM_SNIPPETS,
  SNIPPET_STORAGE_KEY,
  saveCustomSnippets,
  uniqueRecentPrompts,
} from "./promptLibraryModel";

function memoryStorage(): Storage {
  const map = new Map<string, string>();
  return {
    get length() {
      return map.size;
    },
    clear: () => map.clear(),
    getItem: (k: string) => map.get(k) ?? null,
    key: (i: number) => Array.from(map.keys())[i] ?? null,
    removeItem: (k: string) => {
      map.delete(k);
    },
    setItem: (k: string, v: string) => {
      map.set(k, v);
    },
  };
}

describe("promptLibraryModel", () => {
  it("deduplicates prompt history newest-first and filters by multi-token query", () => {
    const recent = uniqueRecentPrompts(["first prompt", "  ", "fix tests", "first prompt", "deploy build"]);
    expect(recent).toEqual(["deploy build", "first prompt", "fix tests"]);
    expect(filterHistory(recent, "first prompt")).toEqual(["first prompt"]);
    expect(filterHistory(recent, "build deploy")).toEqual(["deploy build"]);
  });

  it("filters built-in and custom snippets by title or body", () => {
    expect(filterSnippets(BUILTIN_SNIPPETS, "security").map((s) => s.id)).toEqual(["builtin-review-pr"]);
    expect(filterSnippets(BUILTIN_SNIPPETS, "").length).toBe(BUILTIN_SNIPPETS.length);
  });

  it("persists and loads custom snippets safely with caps", () => {
    const store = memoryStorage();
    saveCustomSnippets([{ id: "c1", title: "My check", body: "Run check" }], store);
    expect(loadCustomSnippets(store)).toEqual([{ id: "c1", title: "My check", body: "Run check" }]);

    saveCustomSnippets([], store);
    expect(store.getItem(SNIPPET_STORAGE_KEY)).toBeNull();

    store.setItem(SNIPPET_STORAGE_KEY, "{bad");
    expect(loadCustomSnippets(store)).toEqual([]);

    const many = Array.from({ length: MAX_CUSTOM_SNIPPETS + 5 }, (_, i) => ({ id: `id-${i}`, title: `T${i}`, body: `B${i}` }));
    saveCustomSnippets(many, store);
    expect(loadCustomSnippets(store).length).toBe(MAX_CUSTOM_SNIPPETS);
  });

  it("detects Ctrl+R shortcut and respects IME composition guards", () => {
    expect(isHistoryShortcut({ key: "r", ctrlKey: true, metaKey: false, altKey: false, isComposing: false, keyCode: 82 })).toBe(true);
    expect(isHistoryShortcut({ key: "r", ctrlKey: false, metaKey: true, altKey: false, isComposing: false, keyCode: 82 })).toBe(false);
    expect(isHistoryShortcut({ key: "r", ctrlKey: true, metaKey: false, altKey: false, isComposing: true, keyCode: 82 })).toBe(false);
    expect(isHistoryShortcut({ key: "r", ctrlKey: true, metaKey: false, altKey: false, isComposing: false, keyCode: 229 })).toBe(false);
  });

  it("derives default snippet title from first non-empty line", () => {
    expect(defaultSnippetTitle("\n  Inspect composer layout  \nMore details")).toBe("Inspect composer layout");
  });
});
