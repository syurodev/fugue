// Where the user stopped reading in each team thread (desktop-app §5.2): the
// newest `#n` seen per (team, thread), kept between runs. It is a small
// per-installation convenience, so a store that cannot be read or written
// leaves every thread unread rather than failing.

const KEY = "fugue.team.read.v1";
const MAX_TEAMS = 64;

export interface CursorStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

export type ReadPositions = Readonly<Record<string, number>>;

export interface ReadCursors {
  /** The newest seen `#n` per thread root ("" is the general channel). */
  get(teamId: string): ReadPositions;
  /** Moves a thread's position forward; a smaller number is ignored. Returns whether it moved. */
  advance(teamId: string, thread: string, seq: number): boolean;
  subscribe(listener: () => void): () => void;
}

// One value for every unread team: useSyncExternalStore needs a snapshot that is stable between changes.
const NO_POSITIONS: ReadPositions = Object.freeze({});

type Document = Record<string, Record<string, number>>;

const isRecord = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);

function readDocument(storage: CursorStorage | undefined): Document {
  if (!storage) return {};
  try {
    const raw = storage.getItem(KEY);
    if (raw === null) return {};
    const parsed: unknown = JSON.parse(raw);
    if (!isRecord(parsed)) return {};
    const doc: Document = {};
    for (const [team, threads] of Object.entries(parsed)) {
      if (!isRecord(threads)) continue;
      const kept: Record<string, number> = {};
      for (const [thread, seq] of Object.entries(threads)) if (typeof seq === "number" && Number.isSafeInteger(seq) && seq > 0) kept[thread] = seq;
      doc[team] = kept;
    }
    return doc;
  } catch {
    return {};
  }
}

export function createReadCursors(storage: CursorStorage | undefined): ReadCursors {
  let doc = readDocument(storage);
  const listeners = new Set<() => void>();
  return {
    get: (teamId) => doc[teamId] ?? NO_POSITIONS,
    advance(teamId, thread, seq) {
      if (!Number.isSafeInteger(seq) || seq <= (doc[teamId]?.[thread] ?? 0)) return false;
      const teams = Object.keys(doc).filter((t) => t !== teamId);
      const dropped = teams.length >= MAX_TEAMS ? teams.slice(0, teams.length - MAX_TEAMS + 1) : [];
      const next: Document = {};
      for (const t of teams) if (!dropped.includes(t)) next[t] = doc[t] ?? {};
      next[teamId] = { ...(doc[teamId] ?? {}), [thread]: seq };
      doc = next;
      try {
        storage?.setItem(KEY, JSON.stringify(doc));
      } catch {
        // Not kept: the position lives for this run only.
      }
      for (const l of listeners) l();
      return true;
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => void listeners.delete(listener);
    },
  };
}
