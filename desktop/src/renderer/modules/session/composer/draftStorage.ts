export const DRAFT_STORAGE_KEY = "fugue.composer.drafts.v1";
export const MAX_PERSISTED_DRAFTS = 50;
export const MAX_PERSISTED_DRAFT_CHARS = 16_384;

function defaultStorage(): Storage | undefined {
  try {
    return typeof globalThis.localStorage !== "undefined" ? globalThis.localStorage : undefined;
  } catch {
    return undefined;
  }
}

/** Loads persisted composer drafts from `localStorage`, returning `{}` on missing or corrupt data. */
export function loadPersistedDrafts(storage?: Pick<Storage, "getItem">): Readonly<Record<string, string>> {
  const store = storage ?? defaultStorage();
  if (!store) return {};
  try {
    const raw = store.getItem(DRAFT_STORAGE_KEY);
    if (!raw) return {};
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) return {};
    const out: Record<string, string> = {};
    let count = 0;
    for (const [k, v] of Object.entries(parsed as Record<string, unknown>)) {
      if (count >= MAX_PERSISTED_DRAFTS) break;
      if (typeof k === "string" && k !== "" && typeof v === "string" && v !== "") {
        out[k] = v.length > MAX_PERSISTED_DRAFT_CHARS ? v.slice(0, MAX_PERSISTED_DRAFT_CHARS) : v;
        count += 1;
      }
    }
    return out;
  } catch {
    return {};
  }
}

/** Persists non-empty composer drafts to `localStorage` with bounded count and length. */
export function savePersistedDrafts(drafts: Readonly<Record<string, string>>, storage?: Pick<Storage, "setItem" | "removeItem">): void {
  const store = storage ?? defaultStorage();
  if (!store) return;
  try {
    const entries = Object.entries(drafts).filter(([k, v]) => k !== "" && v !== "");
    if (entries.length === 0) {
      store.removeItem(DRAFT_STORAGE_KEY);
      return;
    }
    const capped = entries.slice(-MAX_PERSISTED_DRAFTS).map(([k, v]) => [k, v.length > MAX_PERSISTED_DRAFT_CHARS ? v.slice(0, MAX_PERSISTED_DRAFT_CHARS) : v]);
    store.setItem(DRAFT_STORAGE_KEY, JSON.stringify(Object.fromEntries(capped)));
  } catch {
    // Ignore storage quota or disabled-storage errors so typing never breaks.
  }
}
