// One session's transcript read model: pure functions over an immutable state.
// Paged history and live topic items merge into one list keyed by item id; the
// higher revision wins and the list is always sorted by sequence.

import type { TranscriptDeltaVM, TranscriptItemVM, TranscriptLoadError, TranscriptSnapshotVM, TranscriptStateVM } from "./types";

export interface TranscriptSessionState {
  /** Sorted by sequence, one entry per item id. */
  readonly items: readonly TranscriptItemVM[];
  readonly sessionState: string;
  readonly contentLocked: boolean;
  /** A state event reported a stop the host could not prove. */
  readonly stopUnproved: boolean;
  /** The newest durable topic sequence applied; replayed events at or below it are dropped. */
  readonly lastSequence: number;
  readonly lastDeltaSequence: number;
  /** Bumped by every reset; a page read that started before the bump is discarded. */
  readonly generation: number;
  readonly newestLoaded: boolean;
  readonly loadingNewest: boolean;
  /**
   * The smallest sequence received from a page, the cursor of the next older
   * page. Live items never lower it: an old open item from the snapshot sits
   * below the pages not yet read and would skip them.
   */
  readonly pageFloor: number | null;
  /** The host reported older items past the pages read so far. */
  readonly hasMore: boolean;
  readonly loadingOlder: boolean;
  readonly error: TranscriptLoadError | null;
}

export const EMPTY_TRANSCRIPT: TranscriptSessionState = {
  items: [],
  sessionState: "",
  contentLocked: false,
  stopUnproved: false,
  lastSequence: 0,
  lastDeltaSequence: 0,
  generation: 0,
  newestLoaded: false,
  loadingNewest: false,
  pageFloor: null,
  hasMore: false,
  loadingOlder: false,
  error: null,
};

/** Whether `incoming` should replace `held`: a higher revision, or the same revision once the vault unlocked. */
function supersedes(incoming: TranscriptItemVM, held: TranscriptItemVM): boolean {
  if (incoming.revision !== held.revision) return incoming.revision > held.revision;
  return held.contentLocked && !incoming.contentLocked;
}

/**
 * Merges items into a sorted list. A newer revision replaces the held item and
 * ends its streaming view; an equal or older one is ignored. Returns `held`
 * itself when nothing changed, so subscribers see no update.
 */
export function mergeItems(held: readonly TranscriptItemVM[], incoming: readonly TranscriptItemVM[]): readonly TranscriptItemVM[] {
  if (incoming.length === 0) return held;
  const byId = new Map<string, TranscriptItemVM>();
  for (const item of held) byId.set(item.id, item);
  let changed = false;
  for (const item of incoming) {
    const current = byId.get(item.id);
    if (current && !supersedes(item, current)) continue;
    byId.set(item.id, item);
    changed = true;
  }
  if (!changed) return held;
  return [...byId.values()].sort((a, b) => a.sequence - b.sequence);
}

/**
 * Drops everything held and starts from the snapshot's open items. History is
 * read again by page afterwards; nothing of the old state is merged in.
 */
export function applySnapshot(state: TranscriptSessionState, snapshot: TranscriptSnapshotVM, generation = state.generation + 1): TranscriptSessionState {
  const base = { ...EMPTY_TRANSCRIPT, generation };
  const items = snapshot.items.map((item) => ({ ...item, contentLocked: snapshot.contentLocked }));
  return {
    ...base,
    items: mergeItems([], items),
    sessionState: snapshot.sessionState,
    contentLocked: snapshot.contentLocked,
    lastSequence: snapshot.sequence,
  };
}

/**
 * Forgets everything held, for a resync or a new host incarnation that has no
 * snapshot yet. The generation comes from the store's counter, so it never
 * repeats, even across a session's removal.
 */
export function dropState(state: TranscriptSessionState, generation = state.generation + 1): TranscriptSessionState {
  return { ...EMPTY_TRANSCRIPT, generation };
}

const isStale = (state: TranscriptSessionState, sequence: number): boolean => sequence > 0 && sequence <= state.lastSequence;

export function applyItemEvent(state: TranscriptSessionState, sequence: number, item: TranscriptItemVM): TranscriptSessionState {
  if (isStale(state, sequence)) return state;
  const items = mergeItems(state.items, [{ ...item, contentLocked: state.contentLocked }]);
  return { ...state, items, lastSequence: Math.max(state.lastSequence, sequence) };
}

export function applyStateEvent(state: TranscriptSessionState, sequence: number, event: TranscriptStateVM): TranscriptSessionState {
  if (isStale(state, sequence)) return state;
  return {
    ...state,
    stopUnproved: event.stopProof === "" ? state.stopUnproved : event.stopProof !== "proved",
    lastSequence: Math.max(state.lastSequence, sequence),
  };
}

/**
 * Applies a delta: the latest complete view of an open item. A delta whose
 * base is older than the held revision is stale; fields the delta leaves empty
 * keep the durable ones.
 */
export function applyDelta(state: TranscriptSessionState, sequence: number, delta: TranscriptDeltaVM): TranscriptSessionState {
  if (sequence > 0 && sequence <= state.lastDeltaSequence) return state;
  const lastDeltaSequence = Math.max(state.lastDeltaSequence, sequence);
  const index = state.items.findLastIndex((item) => item.id === delta.itemId);
  const held = state.items[index];
  if (!held || delta.baseRevision < held.revision) return { ...state, lastDeltaSequence };
  const view = {
    ...delta.view,
    title: delta.view.title || held.view.title,
    input: delta.view.input || held.view.input,
    steps: delta.view.steps.length > 0 ? delta.view.steps : held.view.steps,
  };
  const items = state.items.map((item, i) => (i === index ? { ...item, streaming: view } : item));
  return { ...state, items, lastDeltaSequence };
}

/** Applies a page read in the generation it started in. A page of an older generation is discarded. */
export function applyPage(
  state: TranscriptSessionState,
  generation: number,
  scope: "newest" | "older",
  page: { readonly items: readonly TranscriptItemVM[]; readonly hasMore: boolean },
): TranscriptSessionState {
  if (generation !== state.generation) return state;
  const lowest = page.items.reduce<number | null>((low, item) => (low === null ? item.sequence : Math.min(low, item.sequence)), null);
  const pageFloor = lowest === null ? state.pageFloor : state.pageFloor === null ? lowest : Math.min(state.pageFloor, lowest);
  return {
    ...state,
    items: mergeItems(state.items, page.items),
    pageFloor,
    // A page that comes back empty cannot lead anywhere, whatever it claims.
    hasMore: page.hasMore && page.items.length > 0,
    newestLoaded: scope === "newest" ? true : state.newestLoaded,
    loadingNewest: scope === "newest" ? false : state.loadingNewest,
    loadingOlder: scope === "older" ? false : state.loadingOlder,
    error: null,
  };
}

export function applyPageFailure(state: TranscriptSessionState, generation: number, scope: "newest" | "older", message: string): TranscriptSessionState {
  if (generation !== state.generation) return state;
  return {
    ...state,
    loadingNewest: scope === "newest" ? false : state.loadingNewest,
    loadingOlder: scope === "older" ? false : state.loadingOlder,
    error: { scope, message },
  };
}
