import { describe, expect, it } from "vitest";
import { dirKey, rootKey } from "./filesModel";
import { createFilesViewStore } from "./viewStore";

describe("filesViewStore", () => {
  it("opens and closes a folder, a root and a workspace independently", () => {
    const store = createFilesViewStore();
    store.getState().toggleDir("w1", "desktop", "src");
    expect(store.getState().dirsOpen.has(dirKey("w1", "desktop", "src"))).toBe(true);
    store.getState().toggleDir("w1", "desktop", "src");
    expect(store.getState().dirsOpen.size).toBe(0);
    store.getState().toggleRoot("w1", "desktop");
    expect(store.getState().rootsClosed.has(rootKey("w1", "desktop"))).toBe(true);
    store.getState().toggleWorkspace("w1", true);
    expect(store.getState().workspaceOpen).toEqual({ w1: false });
    store.getState().toggleWorkspace("w1", false);
    expect(store.getState().workspaceOpen).toEqual({ w1: true });
  });

  it("hides ignored entries until asked", () => {
    const store = createFilesViewStore();
    expect(store.getState().showIgnored).toBe(false);
    store.getState().setShowIgnored(true);
    expect(store.getState().showIgnored).toBe(true);
  });
});
