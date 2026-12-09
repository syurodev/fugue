import { describe, expect, it } from "vitest";
import { DRAFT_STORAGE_KEY, loadPersistedDrafts, MAX_PERSISTED_DRAFT_CHARS, MAX_PERSISTED_DRAFTS, savePersistedDrafts } from "./draftStorage";

function memoryStorage(): Storage {
  const map = new Map<string, string>();
  return {
    get length() {
      return map.size;
    },
    clear: () => map.clear(),
    getItem: (k: string) => map.get(k) ?? null,
    key: (i: number) => Array.from(map.keys())[i] ?? null,
    removeItem: (k: string) => {
      map.delete(k);
    },
    setItem: (k: string, v: string) => {
      map.set(k, v);
    },
  };
}

describe("draftStorage", () => {
  it("saves and reloads non-empty drafts and removes the key when emptied", () => {
    const store = memoryStorage();
    savePersistedDrafts({ s1: "hello", s2: "" }, store);
    expect(loadPersistedDrafts(store)).toEqual({ s1: "hello" });

    savePersistedDrafts({}, store);
    expect(store.getItem(DRAFT_STORAGE_KEY)).toBeNull();
  });

  it("ignores corrupt JSON and caps draft count and length", () => {
    const store = memoryStorage();
    store.setItem(DRAFT_STORAGE_KEY, "{not-valid-json");
    expect(loadPersistedDrafts(store)).toEqual({});

    const many: Record<string, string> = {};
    for (let i = 0; i < MAX_PERSISTED_DRAFTS + 5; i++) {
      many[`s${i}`] = "a".repeat(MAX_PERSISTED_DRAFT_CHARS + 100);
    }
    savePersistedDrafts(many, store);
    const loaded = loadPersistedDrafts(store);
    expect(Object.keys(loaded).length).toBe(MAX_PERSISTED_DRAFTS);
    expect(loaded[`s${MAX_PERSISTED_DRAFTS + 4}`]?.length).toBe(MAX_PERSISTED_DRAFT_CHARS);
  });
});
