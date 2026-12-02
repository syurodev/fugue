// Runs Shiki off the UI thread and answers with tokens only: (text, role)
// pairs per line. The page renders them as spans; it never receives HTML.

/// <reference lib="webworker" />
import { createCssVariablesTheme, createHighlighterCore, type HighlighterCore } from "shiki/core";
import { createJavaScriptRegexEngine } from "shiki/engine/javascript";
import { grammarFor, loadGrammar } from "./languages";
import type { HighlightRequest, HighlightResponse } from "./protocol";
import { roleOfColor } from "./roles";

const THEME = createCssVariablesTheme({ name: "fugue", variablePrefix: "--shiki-", variableDefaults: {}, fontStyle: false });

let highlighter: Promise<HighlighterCore> | undefined;
const loaded = new Set<string>();

function core(): Promise<HighlighterCore> {
  highlighter ??= createHighlighterCore({ themes: [THEME], langs: [], engine: createJavaScriptRegexEngine() });
  return highlighter;
}

async function run(request: HighlightRequest): Promise<HighlightResponse> {
  const grammar = grammarFor(request.lang);
  if (!grammar) return { id: request.id, ok: false };
  const hl = await core();
  if (!loaded.has(grammar)) {
    const mod = loadGrammar(grammar);
    if (!mod) return { id: request.id, ok: false };
    await hl.loadLanguage((await mod) as Parameters<HighlighterCore["loadLanguage"]>[0]);
    loaded.add(grammar);
  }
  const { tokens } = hl.codeToTokens(request.code, { lang: grammar, theme: "fugue" });
  return {
    id: request.id,
    ok: true,
    lines: tokens.map((line) => line.filter((t) => t.content.length > 0).map((t) => ({ text: t.content, role: roleOfColor(t.color) }))),
  };
}

self.onmessage = (event: MessageEvent<HighlightRequest>) => {
  run(event.data).then(
    (response) => self.postMessage(response),
    () => self.postMessage({ id: event.data.id, ok: false } satisfies HighlightResponse),
  );
};
