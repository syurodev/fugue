// The window's saved layout: which host record this window owns, loading it,
// and writing it back with a debounce. No React here; the hook in hooks.ts
// reads it.
//
// The host keeps one record per window, keyed by a UUID the app picks
// (host-api §5.2). A window has no identity that survives a restart, so it
// claims one: the most recently saved record no other open window holds. Open
// windows hold a record with a Web Lock for as long as they live, so two
// windows never write the same record and a restart hands each window its own
// record back. A window that finds none free starts a new record; a window
// that cannot (the host keeps 16) runs without saving.

import { type AppStateActions, isRevisionConflict, type SavedWindowVM } from "./appStateActions";

/** host-api §5.2: the most windows the host stores. */
export const MAX_SAVED_WINDOWS = 16;

/** How long the layout must stay unchanged before it is written. */
export const LAYOUT_SAVE_DELAY_MS = 500;

/** The part of the browser's LockManager the claim uses. */
export interface WindowLocks {
  request(name: string, options: { ifAvailable: true }, callback: (lock: object | null) => Promise<void> | undefined): Promise<unknown>;
}

const lockName = (windowId: string): string => `fugue-window-${windowId}`;

/** Tries to hold the record's lock until the page goes away. */
function tryHold(locks: WindowLocks, windowId: string): Promise<boolean> {
  return new Promise<boolean>((resolve) => {
    void locks.request(lockName(windowId), { ifAvailable: true }, (lock) => {
      resolve(lock !== null);
      // A pending promise keeps the lock; the browser drops it with the page.
      return lock === null ? undefined : new Promise<void>(() => {});
    });
  });
}

export interface ClaimedWindow {
  /** The record this window writes; null when none could be claimed. */
  readonly windowId: string | null;
  /** The record's layout text, null for a new window. */
  readonly layout: string | null;
  readonly revision: bigint;
}

export async function claimWindow(saved: readonly SavedWindowVM[], locks: WindowLocks | undefined, newId: () => string): Promise<ClaimedWindow> {
  const recent = [...saved].sort((a, b) => b.updatedAtMs - a.updatedAtMs);
  for (const candidate of recent) {
    if (!locks || (await tryHold(locks, candidate.windowId))) {
      return { windowId: candidate.windowId, layout: candidate.layout, revision: candidate.revision };
    }
  }
  if (saved.length >= MAX_SAVED_WINDOWS) return { windowId: null, layout: null, revision: 0n };
  const windowId = newId();
  if (locks) await tryHold(locks, windowId);
  return { windowId, layout: null, revision: 0n };
}

export interface WindowLayoutStoreOptions {
  readonly actions: AppStateActions;
  readonly locks?: WindowLocks;
  readonly newId?: () => string;
  readonly delayMs?: number;
  readonly setTimer?: (callback: () => void, ms: number) => unknown;
  readonly clearTimer?: (handle: unknown) => void;
  /** A write failed; the layout of the next change is tried again. */
  readonly onError?: (error: unknown) => void;
}

export interface WindowLayoutStore {
  /** Claims this window's record and returns its layout. Called again it returns the first answer. */
  load(): Promise<ClaimedWindow>;
  /** The newest layout this window holds, written or still waiting; null before a load or when none was ever saved. */
  held(): string | null;
  /** Writes the layout after the debounce. A layout equal to the last one written or loaded is not written. */
  save(layout: string): void;
  /** Writes a waiting layout now. */
  flush(): Promise<void>;
  dispose(): void;
}

export function createWindowLayoutStore(options: WindowLayoutStoreOptions): WindowLayoutStore {
  const { actions, locks, delayMs = LAYOUT_SAVE_DELAY_MS, onError } = options;
  const newId = options.newId ?? (() => crypto.randomUUID());
  const setTimer = options.setTimer ?? ((cb, ms) => setTimeout(cb, ms));
  const clearTimer = options.clearTimer ?? ((h) => clearTimeout(h as ReturnType<typeof setTimeout>));

  let claimed: Promise<ClaimedWindow> | null = null;
  let windowId: string | null = null;
  let revision = 0n;
  let known: string | null = null;
  let latest: string | null = null;
  let waiting: string | null = null;
  let timer: unknown = null;
  let writing: Promise<void> = Promise.resolve();
  let disposed = false;

  const claim = (): Promise<ClaimedWindow> => {
    if (!claimed) {
      claimed = actions
        .listWindows()
        .then((saved) => claimWindow(saved, locks, newId))
        .then((result) => {
          windowId = result.windowId;
          revision = result.revision;
          known = result.layout;
          latest = result.layout;
          return result;
        });
      // A failed claim is tried again by the next call.
      claimed.catch(() => {
        claimed = null;
      });
    }
    return claimed;
  };

  const put = async (layout: string): Promise<void> => {
    try {
      revision = await actions.putWindow(windowId as string, revision, layout);
    } catch (error) {
      if (!isRevisionConflict(error)) throw error;
      // Another writer moved the record: take its revision and write once more.
      const current = (await actions.listWindows()).find((w) => w.windowId === windowId);
      revision = await actions.putWindow(windowId as string, current?.revision ?? 0n, layout);
    }
    known = layout;
  };

  const write = async (): Promise<void> => {
    const layout = waiting;
    waiting = null;
    if (layout === null || layout === known || disposed) return;
    try {
      await claim();
      if (windowId === null) return;
      await put(layout);
    } catch (error) {
      onError?.(error);
    }
  };

  const schedule = (): void => {
    writing = writing.then(write);
  };

  return {
    load: claim,
    held: () => latest,
    save(layout) {
      latest = layout;
      waiting = layout;
      if (timer !== null) clearTimer(timer);
      timer = setTimer(() => {
        timer = null;
        schedule();
      }, delayMs);
    },
    async flush() {
      if (timer !== null) {
        clearTimer(timer);
        timer = null;
      }
      schedule();
      await writing;
    },
    dispose() {
      if (timer !== null) clearTimer(timer);
      timer = null;
      waiting = null;
      disposed = true;
    },
  };
}
