export interface PromptSnippet {
  readonly id: string;
  readonly title: string;
  readonly body: string;
  readonly builtin?: boolean;
}

export const SNIPPET_STORAGE_KEY = "fugue.composer.snippets.v1";
export const MAX_CUSTOM_SNIPPETS = 50;
export const MAX_SNIPPET_TITLE_CHARS = 80;
export const MAX_SNIPPET_BODY_CHARS = 8192;

export const BUILTIN_SNIPPETS: readonly PromptSnippet[] = [
  {
    id: "builtin-review-pr",
    title: "Review PR & security",
    body: "Review the current changes for bugs, tech debt, edge cases, and security vulnerabilities. Propose minimal, clean fixes.",
    builtin: true,
  },
  {
    id: "builtin-fix-tests",
    title: "Fix failing tests",
    body: "Run the failing tests, identify the root cause, fix the implementation or test assumptions, and re-verify until green.",
    builtin: true,
  },
  {
    id: "builtin-explain-arch",
    title: "Explain architecture",
    body: "Trace the execution flow and key modules involved here, noting invariants, boundaries, and potential bottlenecks.",
    builtin: true,
  },
  {
    id: "builtin-write-tests",
    title: "Write unit tests",
    body: "Add focused unit tests covering happy paths, boundary conditions, and error handling for the recently modified code.",
    builtin: true,
  },
];

function defaultStorage(): Storage | undefined {
  try {
    return typeof globalThis.localStorage !== "undefined" ? globalThis.localStorage : undefined;
  } catch {
    return undefined;
  }
}

/** Loads custom user snippets from `localStorage`, returning `[]` on missing or corrupt data. */
export function loadCustomSnippets(storage?: Pick<Storage, "getItem">): readonly PromptSnippet[] {
  const store = storage ?? defaultStorage();
  if (!store) return [];
  try {
    const raw = store.getItem(SNIPPET_STORAGE_KEY);
    if (!raw) return [];
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const out: PromptSnippet[] = [];
    for (const item of parsed) {
      if (out.length >= MAX_CUSTOM_SNIPPETS) break;
      if (typeof item !== "object" || item === null) continue;
      const rec = item as Record<string, unknown>;
      if (typeof rec.id !== "string" || !rec.id || typeof rec.title !== "string" || typeof rec.body !== "string") continue;
      const title = rec.title.trim().slice(0, MAX_SNIPPET_TITLE_CHARS);
      const body = rec.body.slice(0, MAX_SNIPPET_BODY_CHARS);
      if (!title || !body.trim()) continue;
      out.push({ id: rec.id, title, body });
    }
    return out;
  } catch {
    return [];
  }
}

/** Persists custom user snippets to `localStorage` with bounded count and field lengths. */
export function saveCustomSnippets(snippets: readonly PromptSnippet[], storage?: Pick<Storage, "setItem" | "removeItem">): void {
  const store = storage ?? defaultStorage();
  if (!store) return;
  try {
    const cleaned = snippets
      .filter((s) => !s.builtin && s.id !== "" && s.title.trim() !== "" && s.body.trim() !== "")
      .slice(0, MAX_CUSTOM_SNIPPETS)
      .map((s) => ({
        id: s.id,
        title: s.title.trim().slice(0, MAX_SNIPPET_TITLE_CHARS),
        body: s.body.slice(0, MAX_SNIPPET_BODY_CHARS),
      }));
    if (cleaned.length === 0) {
      store.removeItem(SNIPPET_STORAGE_KEY);
      return;
    }
    store.setItem(SNIPPET_STORAGE_KEY, JSON.stringify(cleaned));
  } catch {
    // Ignore storage quota or disabled-storage errors.
  }
}

/** Deduplicates prompt history from newest to oldest, skipping blank entries. */
export function uniqueRecentPrompts(prompts: readonly string[], limit = 100): readonly string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (let i = prompts.length - 1; i >= 0 && out.length < limit; i--) {
    const item = prompts[i];
    if (!item || item.trim() === "" || seen.has(item)) continue;
    seen.add(item);
    out.push(item);
  }
  return out;
}

function matchesTokens(haystack: string, query: string): boolean {
  const tokens = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  if (tokens.length === 0) return true;
  const hay = haystack.toLowerCase();
  return tokens.every((tok) => hay.includes(tok));
}

/** Filters deduplicated history prompts by multi-token case-insensitive match. */
export function filterHistory(prompts: readonly string[], query: string): readonly string[] {
  return prompts.filter((p) => matchesTokens(p, query));
}

/** Filters snippets by matching tokens against title or body. */
export function filterSnippets(snippets: readonly PromptSnippet[], query: string): readonly PromptSnippet[] {
  return snippets.filter((s) => matchesTokens(`${s.title}\n${s.body}`, query));
}

/** Returns true for `Ctrl+R` (searchable history shortcut) when IME is not composing. */
export function isHistoryShortcut(event: {
  readonly key: string;
  readonly ctrlKey: boolean;
  readonly metaKey: boolean;
  readonly altKey: boolean;
  readonly isComposing: boolean;
  readonly keyCode: number;
}): boolean {
  if (event.isComposing || event.keyCode === 229) return false;
  return event.ctrlKey && !event.metaKey && !event.altKey && event.key.toLowerCase() === "r";
}

/** Derives a default snippet title from the first non-empty line of text. */
export function defaultSnippetTitle(text: string): string {
  const firstLine =
    text
      .split("\n")
      .map((l) => l.trim())
      .find((l) => l !== "") ?? "Saved prompt";
  return firstLine.slice(0, MAX_SNIPPET_TITLE_CHARS);
}
