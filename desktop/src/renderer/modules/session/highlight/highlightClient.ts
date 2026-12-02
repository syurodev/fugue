// The page's side of the highlight worker: one lazily created worker, a small
// cache by (language, code), and the state a code block reads. Until tokens
// arrive (or when the language is unknown) a block shows plain text.

import { useEffect, useState } from "react";
import type { SyntaxToken } from "../../../../kit";
import HighlightWorker from "./highlight.worker?worker";
import { HIGHLIGHT_MAX_CHARS, type HighlightResponse } from "./protocol";

type Lines = readonly (readonly SyntaxToken[])[];

const CACHE_LIMIT = 200;
const cache = new Map<string, Lines | null>();
const pending = new Map<number, (lines: Lines | null) => void>();
const inflight = new Map<string, Promise<Lines | null>>();
let worker: Worker | undefined;
let nextId = 1;

function ensureWorker(): Worker {
  if (worker) return worker;
  worker = new HighlightWorker();
  worker.onmessage = (event: MessageEvent<HighlightResponse>) => {
    const done = pending.get(event.data.id);
    pending.delete(event.data.id);
    done?.(event.data.ok ? event.data.lines : null);
  };
  return worker;
}

/** Tokens for the code, or null when it cannot be highlighted. Asks the worker once per distinct (language, code). */
export function highlight(code: string, lang: string): Promise<Lines | null> {
  if (code.length > HIGHLIGHT_MAX_CHARS) return Promise.resolve(null);
  const key = `${lang}\u0000${code}`;
  const hit = cache.get(key);
  if (hit !== undefined) return Promise.resolve(hit);
  const running = inflight.get(key);
  if (running) return running;
  const id = nextId++;
  const promise = new Promise<Lines | null>((resolve) => {
    pending.set(id, resolve);
    ensureWorker().postMessage({ id, code, lang });
  }).then((lines) => {
    inflight.delete(key);
    if (cache.size >= CACHE_LIMIT) cache.delete(cache.keys().next().value as string);
    cache.set(key, lines);
    return lines;
  });
  inflight.set(key, promise);
  return promise;
}

/** The highlighted lines of a block: undefined (plain text) until the worker answers, and for languages it does not know. */
export function useHighlight(code: string, lang: string, enabled = true): Lines | undefined {
  const [state, setState] = useState<{ key: string; lines: Lines } | null>(null);
  const key = `${lang}\u0000${code}`;
  useEffect(() => {
    if (!enabled || lang === "") return;
    let live = true;
    void highlight(code, lang).then((lines) => {
      if (live && lines) setState({ key, lines });
    });
    return () => {
      live = false;
    };
  }, [code, lang, enabled, key]);
  return state?.key === key ? state.lines : undefined;
}
