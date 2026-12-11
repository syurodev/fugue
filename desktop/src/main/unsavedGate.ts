// Decides whether a window close must first ask the renderer about unsaved
// editor buffers (FE-07). Pure state, no Electron: the window manager feeds it
// IPC input and close events and acts on the verdict.

export const MAX_UNSAVED_COUNT = 10_000;

export type UnsavedCloseVerdict =
  /** Continue into the normal close flow. */
  | "pass"
  /** Prevent the close and ask the renderer. */
  | "request";

export class UnsavedGate {
  private readonly counts = new Map<number, number>();
  private readonly pending = new Set<number>();
  private readonly confirmed = new Set<number>();

  /** Stores the latest count for a window. Non-integers, negatives and values above the cap are ignored. */
  setCount(windowId: number, count: unknown): void {
    if (typeof count !== "number" || !Number.isInteger(count) || count < 0 || count > MAX_UNSAVED_COUNT) return;
    if (count === 0) {
      this.counts.delete(windowId);
      return;
    }
    this.counts.set(windowId, count);
  }

  count(windowId: number): number {
    return this.counts.get(windowId) ?? 0;
  }

  /**
   * Called from the window `close` event (and so also by a quit, which closes every window). A second close while a request is
   * outstanding asks again instead of staying silent: if the renderer lost its dialog, the window must not become impossible to close.
   */
  onClose(windowId: number): UnsavedCloseVerdict {
    if (this.confirmed.delete(windowId)) return "pass";
    if (this.count(windowId) === 0) return "pass";
    this.pending.add(windowId);
    return "request";
  }

  /**
   * Applies the renderer's answer. Returns true when the caller should close
   * the window again; that next close skips the gate exactly once. An answer
   * with no outstanding request is ignored.
   */
  resolve(windowId: number, proceed: boolean): boolean {
    if (!this.pending.delete(windowId)) return false;
    if (!proceed) return false;
    this.confirm(windowId);
    return true;
  }

  /** Lets the next close skip the gate once (also used by CloseGuard's own re-close). */
  confirm(windowId: number): void {
    this.confirmed.add(windowId);
  }

  /** The renderer can no longer answer (it crashed, hung or reloaded): what it reported and any question to it are void. */
  reset(windowId: number): void {
    this.counts.delete(windowId);
    this.pending.delete(windowId);
  }

  clearWindow(windowId: number): void {
    this.counts.delete(windowId);
    this.pending.delete(windowId);
    this.confirmed.delete(windowId);
  }
}
