import type { LanguageSupport } from "@codemirror/language";
import { LanguageDescription } from "@codemirror/language";
import { languages } from "@codemirror/language-data";

const loaded = new Map<string, Promise<LanguageSupport | null>>();

/**
 * The language pack for a file name, loaded on demand and cached by the pack's name. A file with no known language, and a pack that
 * fails to load, give null: the editor stays plain text, typing is never blocked on a pack.
 */
export function loadLanguage(fileName: string): Promise<LanguageSupport | null> {
  const description = LanguageDescription.matchFilename(languages, fileName);
  if (!description) return Promise.resolve(null);
  let pending = loaded.get(description.name);
  if (!pending) {
    pending = description.load().catch(() => null);
    loaded.set(description.name, pending);
  }
  return pending;
}
