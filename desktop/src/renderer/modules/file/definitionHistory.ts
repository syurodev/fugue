// Back and Forward after a go to definition (file editor §6): the places the user jumped from, in a window. Pure, so the
// table is testable without a DOM. A place is a tab path (the identity the File slot keeps) and a 1-based line and column.

export interface Place {
  readonly path: string;
  readonly line: number;
  readonly column: number;
}

export interface Navigation {
  readonly back: readonly Place[];
  readonly forward: readonly Place[];
}

export const EMPTY_NAVIGATION: Navigation = { back: [], forward: [] };

/** The most places Back remembers; older ones are forgotten first. */
export const MAX_HISTORY = 50;

/** The user jumped away from `from`: it becomes the place Back returns to, and Forward is forgotten. */
export function visit(history: Navigation, from: Place): Navigation {
  return { back: [...history.back, from].slice(-MAX_HISTORY), forward: [] };
}

/** Back from `current`: the place to go to and the history after it, or undefined when there is none. */
export function goBack(history: Navigation, current: Place): { readonly to: Place; readonly history: Navigation } | undefined {
  const to = history.back.at(-1);
  if (!to) return undefined;
  return { to, history: { back: history.back.slice(0, -1), forward: [...history.forward, current].slice(-MAX_HISTORY) } };
}

/** Forward from `current`: the mirror of `goBack`. */
export function goForward(history: Navigation, current: Place): { readonly to: Place; readonly history: Navigation } | undefined {
  const to = history.forward.at(-1);
  if (!to) return undefined;
  return { to, history: { back: [...history.back, current].slice(-MAX_HISTORY), forward: history.forward.slice(0, -1) } };
}

/** A tab that was closed can no longer be returned to: its places leave the history. */
export function forget(history: Navigation, open: ReadonlySet<string>): Navigation {
  return { back: history.back.filter((p) => open.has(p.path)), forward: history.forward.filter((p) => open.has(p.path)) };
}
