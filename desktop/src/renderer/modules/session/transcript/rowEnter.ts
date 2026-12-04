// Which transcript rows enter with a fade and rise, and when each starts (desktop-app §5.4, "Chuyển động").
// Pure: no React, no DOM, the clock is an argument. A row enters only when it arrived live while the
// transcript was open; rows that arrive together start 60 ms apart, at most 6 wait, the rest show at once.

export const ENTER_STAGGER_MS = 60;
export const ENTER_MAX_WAITING = 6;
/** How long an arrival stays claimable: a row the virtual list mounts a moment later still enters. */
export const ENTER_WINDOW_MS = 1500;

export interface EnterQueue {
  /** The delay before a row that is ready now starts, or undefined when it must show at once (queue full). */
  admit(now: number): number | undefined;
}

export function createEnterQueue(): EnterQueue {
  let nextStart = 0;
  return {
    admit(now) {
      const start = Math.max(now, nextStart);
      const delay = start - now;
      if (delay > ENTER_MAX_WAITING * ENTER_STAGGER_MS) return undefined;
      nextStart = start + ENTER_STAGGER_MS;
      return delay;
    },
  };
}

export interface ClaimContext {
  /** The row is in or near the visible area and has a box (a row in a collapsed group has none). */
  readonly visible: boolean;
  readonly reducedMotion: boolean;
}

export interface RowEnterController {
  /** The ids present when the first page arrived: history, never animated. */
  baseline(ids: Iterable<string>): void;
  readonly hasBaseline: boolean;
  /** Takes the live ids; each one not seen before becomes claimable. Idempotent. */
  observe(liveIds: readonly string[], now: number): void;
  /** Called by a mounted row: its start delay in ms when it should enter, undefined when it shows at once. */
  claim(id: string, now: number, context: ClaimContext): number | undefined;
}

export function createRowEnterController(): RowEnterController {
  const seen = new Set<string>();
  const pending = new Map<string, number>();
  const queue = createEnterQueue();
  let hasBaseline = false;
  return {
    get hasBaseline() {
      return hasBaseline;
    },
    baseline(ids) {
      if (hasBaseline) return;
      hasBaseline = true;
      for (const id of ids) seen.add(id);
    },
    observe(liveIds, now) {
      if (!hasBaseline) return;
      // A row never mounted (arrived offscreen, the list never scrolled to it) cannot enter any more.
      for (const [id, arrived] of pending) if (now - arrived > ENTER_WINDOW_MS) pending.delete(id);
      for (const id of liveIds) {
        if (seen.has(id)) continue;
        seen.add(id);
        pending.set(id, now);
      }
    },
    claim(id, now, { visible, reducedMotion }) {
      const arrived = pending.get(id);
      if (arrived === undefined) return undefined;
      pending.delete(id);
      if (now - arrived > ENTER_WINDOW_MS || !visible || reducedMotion) return undefined;
      return queue.admit(now);
    },
  };
}
