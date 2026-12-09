// One session's transcript read model: pure functions over an immutable state.
// Paged history and live topic items merge into one list keyed by item id; the
// higher revision wins and the list is always sorted by sequence.

import type {
  TranscriptDeltaVM,
  TranscriptItemVM,
  TranscriptKindName,
  TranscriptLoadError,
  TranscriptMetaVM,
  TranscriptSnapshotVM,
  TranscriptStateVM,
  TranscriptViewVM,
} from "./types";

export interface TranscriptSessionState {
  /** Sorted by sequence, one entry per item id (provisional streaming items stay at the tail). */
  readonly items: readonly TranscriptItemVM[];
  readonly sessionState: string;
  readonly contentLocked: boolean;
  /** A state event reported a stop the host could not prove. */
  readonly stopUnproved: boolean;
  /** The newest durable topic sequence applied; replayed events at or below it are dropped. */
  readonly lastSequence: number;
  readonly lastDeltaSequence: number;
  /** Active turn reported by snapshot or state events; null when idle or unknown. */
  readonly runningTurnId: string | null;
  readonly runningTurnOrigin: string;
  /** Highest delta baseRevision seen per provisional item id, to drop stale out-of-order deltas. */
  readonly provisionalRevisions: Readonly<Record<string, number>>;
  /**
   * Ids of items that arrived through a live topic event since the last reset: a durable item event for an
   * id not held, or the delta that created a provisional item. Pages and snapshots never add to it, so a view
   * can tell a row that arrived while it was open from history (desktop-app §5.4, motion).
   */
  readonly liveIds: readonly string[];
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
  runningTurnId: null,
  runningTurnOrigin: "",
  provisionalRevisions: {},
  liveIds: [],
  generation: 0,
  newestLoaded: false,
  loadingNewest: false,
  pageFloor: null,
  hasMore: false,
  loadingOlder: false,
  error: null,
};

const EMPTY_META: TranscriptMetaVM = {
  origin: "",
  model: "",
  reasoningState: "",
  tool: "",
  status: "",
  exitCode: undefined,
  durationMillis: 0,
  workerId: "",
  changeKind: "",
  linesAdded: 0,
  linesRemoved: 0,
  requestKind: "",
  decision: "",
  decider: "",
  receipt: "",
  stepCount: 0,
  currentStep: 0,
  source: "",
  proposalId: "",
  agentCount: 0,
  taskId: "",
  agent: "",
  inputTokens: 0,
  outputTokens: 0,
  cacheTokens: 0,
  cost: 0,
  account: "",
  window: "",
  used: 0,
  resetAt: "",
  level: "",
  code: "",
  contentTruncated: false,
  rawTruncated: false,
  originalContentBytes: 0,
  originalRawBytes: 0,
  filesAdded: 0,
  filesModified: 0,
  filesDeleted: 0,
  filesRenamed: 0,
  overlapped: false,
  background: false,
};

const EMPTY_VIEW: TranscriptViewVM = {
  text: "",
  truncated: false,
  cutAt: 0,
  omittedBytes: 0,
  title: "",
  input: "",
  steps: [],
  files: [],
};

/** How many live ids are kept: only recent arrivals matter to a view, so the list stays small. */
export const LIVE_IDS_KEPT = 64;

const withLiveId = (ids: readonly string[], id: string): readonly string[] => [...ids.slice(-(LIVE_IDS_KEPT - 1)), id];

const isSessionClosedState = (state: string): boolean => state === "closed" || state === "detached";

/** The kind a provisional item takes: the host's when it sends one, else inferred from the view. */
function kindForDelta(delta: TranscriptDeltaVM): TranscriptKindName | null {
  if (delta.kind !== "" && delta.kind !== "unspecified") return delta.kind;
  return inferKindFromView(delta.view);
}

/** Infers an item kind from a delta's view when the item has not been stored yet and the host sent no kind. */
function inferKindFromView(view: TranscriptViewVM): TranscriptKindName | null {
  if (view.steps.length > 0) return "plan";
  if (view.files.length > 0) return "file_change";
  if (view.input !== "") return "tool_call";
  if (view.title === "" && view.text !== "") return "assistant_message";
  return null;
}

function runningTurnForDelta(state: TranscriptSessionState): { turnId: string; turnOrigin: string } {
  if (state.runningTurnId) return { turnId: state.runningTurnId, turnOrigin: state.runningTurnOrigin };
  const lastUser = state.items.findLast((item) => item.kind === "user_message");
  if (lastUser) return { turnId: lastUser.turnId, turnOrigin: lastUser.turnOrigin };
  return { turnId: "", turnOrigin: "" };
}

function pruneProvisionalRevisions(revs: Readonly<Record<string, number>>, items: readonly TranscriptItemVM[]): Readonly<Record<string, number>> {
  const keys = Object.keys(revs);
  if (keys.length === 0) return revs;
  const provisionalIds = new Set<string>();
  for (const item of items) {
    if (item.provisional) provisionalIds.add(item.id);
  }
  if (keys.every((k) => provisionalIds.has(k))) return revs;
  const next: Record<string, number> = {};
  for (const k of keys) {
    const rev = revs[k];
    if (provisionalIds.has(k) && rev !== undefined) next[k] = rev;
  }
  return next;
}

/** Whether `incoming` should replace `held`: a durable item always supersedes a provisional one, else higher revision or unlocked content wins. */
function supersedes(incoming: TranscriptItemVM, held: TranscriptItemVM): boolean {
  if (Boolean(held.provisional) !== Boolean(incoming.provisional)) return Boolean(held.provisional);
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
  return [...byId.values()].sort((a, b) => {
    if (Boolean(a.provisional) !== Boolean(b.provisional)) return a.provisional ? 1 : -1;
    return a.sequence - b.sequence;
  });
}

/**
 * Drops everything held and starts from the snapshot's open items. History is
 * read again by page afterwards; nothing of the old state is merged in.
 */
export function applySnapshot(state: TranscriptSessionState, snapshot: TranscriptSnapshotVM, generation = state.generation + 1): TranscriptSessionState {
  const base = { ...EMPTY_TRANSCRIPT, generation };
  const items = snapshot.items.map((item) => ({ ...item, contentLocked: snapshot.contentLocked }));
  const runningTurn = isSessionClosedState(snapshot.sessionState) ? undefined : snapshot.turns?.findLast((t) => t.state === "running" || t.outcome === "");
  return {
    ...base,
    items: mergeItems([], items),
    sessionState: snapshot.sessionState,
    contentLocked: snapshot.contentLocked,
    lastSequence: snapshot.sequence,
    runningTurnId: runningTurn?.turnId ?? null,
    runningTurnOrigin: runningTurn?.turnOrigin ?? "",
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

/**
 * The live item event carries no timestamps (only the stored entry does), so the group duration
 * ("Worked for 4s") would have nothing to measure. The arrival time stands in: the first event of
 * an item sets its start, every later one moves its end, as the host does when it stores the item.
 */
export function applyItemEvent(
  state: TranscriptSessionState,
  sequence: number,
  item: TranscriptItemVM,
  now: string = new Date().toISOString(),
): TranscriptSessionState {
  if (isStale(state, sequence)) return state;
  const held = state.items.find((candidate) => candidate.id === item.id);
  const isNew = held === undefined;
  const stamped = { ...item, createdAt: item.createdAt || held?.createdAt || now, updatedAt: item.updatedAt || now };
  const items = mergeItems(state.items, [{ ...stamped, contentLocked: state.contentLocked }]);
  const provisionalRevisions = pruneProvisionalRevisions(state.provisionalRevisions, items);
  const liveIds = isNew && items !== state.items ? withLiveId(state.liveIds, item.id) : state.liveIds;
  return { ...state, items, provisionalRevisions, liveIds, lastSequence: Math.max(state.lastSequence, sequence) };
}

export function applyStateEvent(state: TranscriptSessionState, sequence: number, event: TranscriptStateVM): TranscriptSessionState {
  if (isStale(state, sequence)) return state;
  const lastSequence = Math.max(state.lastSequence, sequence);
  const stopUnproved = event.stopProof === "" ? state.stopUnproved : event.stopProof !== "proved";
  const sessionState = event.state !== "" ? event.state : state.sessionState;

  const isSessionStop = isSessionClosedState(event.state);
  const isTurnEnd =
    event.outcome !== "" ||
    event.failureCode !== "" ||
    event.state === "ended" ||
    event.state === "failed" ||
    event.state === "interrupted" ||
    event.state === "completed" ||
    (event.turnId === "" && (event.state === "ready" || event.state === "idle"));

  let runningTurnId = state.runningTurnId;
  let runningTurnOrigin = state.runningTurnOrigin;
  let items = state.items;
  let provisionalRevisions = state.provisionalRevisions;

  if (isSessionStop) {
    runningTurnId = null;
    runningTurnOrigin = "";
    if (items.some((i) => i.provisional)) {
      items = items.filter((i) => !i.provisional);
      provisionalRevisions = pruneProvisionalRevisions(provisionalRevisions, items);
    }
  } else if (isTurnEnd) {
    if (event.turnId === "" || event.turnId === runningTurnId) {
      runningTurnId = null;
      runningTurnOrigin = "";
    }
    const shouldDrop = (i: TranscriptItemVM) => Boolean(i.provisional) && (event.turnId === "" || i.turnId === event.turnId || i.turnId === "");
    if (items.some(shouldDrop)) {
      items = items.filter((i) => !shouldDrop(i));
      provisionalRevisions = pruneProvisionalRevisions(provisionalRevisions, items);
    }
  } else if (event.turnId !== "") {
    runningTurnId = event.turnId;
    runningTurnOrigin = event.turnOrigin;
  }

  return {
    ...state,
    items,
    sessionState,
    stopUnproved,
    lastSequence,
    runningTurnId,
    runningTurnOrigin,
    provisionalRevisions,
  };
}

/**
 * Applies a delta: the latest complete view of an open item. When no durable
 * item exists yet for `delta.itemId`, creates a provisional streaming item at
 * the end of the list with the delta's kind, or the kind inferred from the view
 * when the host sent none. A delta whose
 * sequence or base is older than what is held is stale and ignored.
 */
export function applyDelta(state: TranscriptSessionState, sequence: number, delta: TranscriptDeltaVM): TranscriptSessionState {
  if (sequence > 0 && sequence <= state.lastDeltaSequence) return state;
  const lastDeltaSequence = Math.max(state.lastDeltaSequence, sequence);
  const index = state.items.findLastIndex((item) => item.id === delta.itemId);
  const held = state.items[index];
  if (!held) {
    if (!delta.itemId || isSessionClosedState(state.sessionState)) {
      return lastDeltaSequence === state.lastDeltaSequence ? state : { ...state, lastDeltaSequence };
    }
    const kind = kindForDelta(delta);
    if (kind === null) {
      return lastDeltaSequence === state.lastDeltaSequence ? state : { ...state, lastDeltaSequence };
    }
    const { turnId, turnOrigin } = runningTurnForDelta(state);
    const maxSeq = state.items.reduce((max, item) => Math.max(max, item.sequence), state.lastSequence);
    const provisional: TranscriptItemVM = {
      id: delta.itemId,
      turnId,
      kind,
      sequence: maxSeq + 1,
      revision: 0,
      createdAt: "",
      updatedAt: "",
      metadata: EMPTY_META,
      view: EMPTY_VIEW,
      contentLocked: state.contentLocked,
      turnOrigin,
      streaming: delta.view,
      provisional: true,
    };
    return {
      ...state,
      items: [...state.items, provisional],
      lastDeltaSequence,
      liveIds: withLiveId(state.liveIds, delta.itemId),
      provisionalRevisions: { ...state.provisionalRevisions, [delta.itemId]: delta.baseRevision },
    };
  }
  const minBaseRevision = held.provisional ? (state.provisionalRevisions[held.id] ?? 0) : held.revision;
  if (delta.baseRevision < minBaseRevision) {
    return lastDeltaSequence === state.lastDeltaSequence ? state : { ...state, lastDeltaSequence };
  }
  const baseView = held.provisional ? (held.streaming ?? held.view) : held.view;
  const view = {
    ...delta.view,
    title: delta.view.title || baseView.title,
    input: delta.view.input || baseView.input,
    steps: delta.view.steps.length > 0 ? delta.view.steps : baseView.steps,
    hook: delta.view.hook ?? baseView.hook,
  };
  const items = state.items.map((item, i) => (i === index ? { ...item, streaming: view } : item));
  const provisionalRevisions =
    held.provisional && delta.baseRevision > minBaseRevision ? { ...state.provisionalRevisions, [held.id]: delta.baseRevision } : state.provisionalRevisions;
  return { ...state, items, lastDeltaSequence, provisionalRevisions };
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
  const items = mergeItems(state.items, page.items);
  return {
    ...state,
    items,
    provisionalRevisions: pruneProvisionalRevisions(state.provisionalRevisions, items),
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
