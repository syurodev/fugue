// Unsaved editor buffers (FUG-265, FE-07). Slots that hold some register a source here; the frame asks it before a slot
// closes and the window asks it before it closes, and tells the main process how many there are. A buffer lives only in
// the renderer's memory, so this is the one place that knows it would be lost.

export interface UnsavedSource {
  /** Display names of the files with unsaved changes. */
  names(): readonly string[];
  /** True when this file's buffer has unsaved changes (an open tab is never dropped to make room while it is). */
  has(path: string): boolean;
  /** Saves every unsaved buffer; resolves true when all of them were written. */
  saveAll(): Promise<boolean>;
  /** Display names of the files that hold an open database transaction (FUG-293): closing them rolls it back, so the user is asked first. */
  transactions?(): readonly string[];
  /** Rolls every open transaction back; resolves true when all of them ended. */
  rollbackAll?(): Promise<boolean>;
}

const sources = new Map<string, UnsavedSource>();
const listeners = new Set<() => void>();
let total = 0;

const held = (s: UnsavedSource): readonly string[] => s.transactions?.() ?? [];

const countAll = (): number => {
  let n = 0;
  for (const s of sources.values()) n += s.names().length + held(s).length;
  return n;
};

/** Registers a slot's source. Returns the function that removes it. */
export function registerUnsaved(slotId: string, source: UnsavedSource): () => void {
  sources.set(slotId, source);
  notifyUnsaved();
  return () => {
    if (sources.get(slotId) === source) sources.delete(slotId);
    notifyUnsaved();
  };
}

/** A registered source's count may have changed. Listeners hear only when the window's total did. */
export function notifyUnsaved(): void {
  const next = countAll();
  if (next === total) return;
  total = next;
  for (const l of [...listeners]) l();
}

export function subscribeUnsaved(listener: () => void): () => void {
  listeners.add(listener);
  return () => void listeners.delete(listener);
}

export const unsavedTotal = (): number => total;

export function unsavedOfSlot(slotId: string): UnsavedSource | undefined {
  const s = sources.get(slotId);
  return s && s.names().length + held(s).length > 0 ? s : undefined;
}

export function slotHasUnsaved(slotId: string, path: string): boolean {
  return sources.get(slotId)?.has(path) ?? false;
}

/** Every source with unsaved buffers, for the window-close question. */
export function allUnsaved(): {
  readonly names: readonly string[];
  readonly transactions: readonly string[];
  saveAll(): Promise<boolean>;
  rollbackAll(): Promise<boolean>;
} {
  const live = [...sources.values()].filter((s) => s.names().length + held(s).length > 0);
  return {
    names: live.flatMap((s) => s.names()),
    transactions: live.flatMap(held),
    saveAll: async () => {
      const results = await Promise.all(live.filter((s) => s.names().length > 0).map((s) => s.saveAll()));
      return results.every(Boolean);
    },
    rollbackAll: async () => {
      const results = await Promise.all(live.map((s) => s.rollbackAll?.() ?? Promise.resolve(true)));
      return results.every(Boolean);
    },
  };
}
