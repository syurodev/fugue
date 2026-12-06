import { describe, expect, it } from "vitest";
import { createWorkitemsViewStore } from "./viewStore";

describe("workitems view store", () => {
  it("changes the sidebar view and drops the selection", () => {
    const store = createWorkitemsViewStore();
    store.getState().selectItem("item-1");
    store.getState().selectView("mine");
    expect(store.getState().viewId).toBe("mine");
    expect(store.getState().selectedItemId).toBeNull();
    expect(store.getState().selectionEpoch).toBe(2);
  });

  it("keeps the view when it is re-picked and drops the selection on a new filter", () => {
    const store = createWorkitemsViewStore();
    store.getState().selectView("mine");
    const before = store.getState().selectionEpoch;
    store.getState().selectView("mine");
    expect(store.getState().selectionEpoch).toBe(before);
    store.getState().selectItem("item-2");
    store.getState().setQuery("PROJ");
    expect(store.getState().query).toBe("PROJ");
    expect(store.getState().selectedItemId).toBeNull();
  });

  it("tracks grouping, columns and collapsed groups", () => {
    const store = createWorkitemsViewStore();
    store.getState().setGrouping("project");
    expect(store.getState().display.grouping).toBe("project");
    store.getState().setColumn("prs", false);
    expect(store.getState().display.columns.prs).toBe(false);
    store.getState().setGroupCollapsed("project:PROJ", true);
    expect(store.getState().display.collapsed.has("project:PROJ")).toBe(true);
    store.getState().setGroupCollapsed("project:PROJ", false);
    expect(store.getState().display.collapsed.size).toBe(0);
  });
});
