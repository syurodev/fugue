import { describe, expect, it } from "vitest";
import { decodeLayout, decodeSidebarPrefs, encodeLayout, LAYOUT_SCHEMA_VERSION } from "./layoutDocument";
import { createInitialSlotGrid, listSlots, slotGridReducer } from "./slotGridModel";
import type { SlotGridState } from "./types";

const known = new Set(["s1", "s2"]);

function grid(): SlotGridState {
  let state = createInitialSlotGrid("2-up", [
    { kind: "session", title: "x", sessionId: "s1", workspaceId: "ws1" },
    { kind: "inbox", title: "Approvals Inbox" },
  ]);
  state = slotGridReducer(state, {
    type: "split_slot",
    slotId: "slot-1",
    direction: "down",
    pane: { kind: "session", title: "y", sessionId: "s2", workspaceId: "ws2" },
  });
  return state;
}

describe("layout document", () => {
  it("is versioned JSON of kinds and object ids, with no titles or content", () => {
    const doc = JSON.parse(encodeLayout(grid()));
    expect(doc.schema_version).toBe(LAYOUT_SCHEMA_VERSION);
    expect(doc.columns).toEqual([
      {
        weight: 1.25,
        slots: [
          { kind: "session", session_id: "s1", workspace_id: "ws1" },
          { kind: "session", session_id: "s2", workspace_id: "ws2" },
        ],
      },
      { weight: 1, slots: [{ kind: "inbox" }] },
    ]);
    expect(JSON.stringify(doc)).not.toContain("Approvals");
  });

  it("restores the same grid: columns, rows, weights, kinds, the active slot and the filled slot", () => {
    let state = grid();
    state = slotGridReducer(state, { type: "focus_slot", slotId: "slot-3" });
    state = slotGridReducer(state, { type: "toggle_maximize", slotId: "slot-3" });
    const back = decodeLayout(encodeLayout(state), known);
    expect(back).not.toBeNull();
    const flat = listSlots(back as SlotGridState).map((p) => `${p.colIndex}.${p.rowIndex}:${p.pane.kind}:${p.pane.sessionId ?? ""}`);
    expect(flat).toEqual(listSlots(state).map((p) => `${p.colIndex}.${p.rowIndex}:${p.pane.kind}:${p.pane.sessionId ?? ""}`));
    expect(back?.columns.map((c) => c.widthWeight)).toEqual([1.25, 1]);
    const active = listSlots(back as SlotGridState).find((p) => p.pane.id === back?.activeSlotId);
    expect(active?.pane.sessionId).toBe("s2");
    expect(back?.maximizedSlotId).toBe(back?.activeSlotId);
    // New slots after a restore never reuse a restored id.
    const ids = new Set(listSlots(back as SlotGridState).map((p) => p.pane.id));
    expect(ids.has(`slot-${back?.nextIdSeq}`)).toBe(false);
  });

  it("never saves a draft session: its slot is saved as an empty one", () => {
    const state = createInitialSlotGrid("1-up", [{ kind: "session", title: "New session", workspaceId: "ws1" }]);
    const doc = JSON.parse(encodeLayout(state));
    expect(doc.columns[0].slots).toEqual([{ kind: "empty" }]);
    expect(encodeLayout(state)).not.toContain("ws1");
    const back = decodeLayout(encodeLayout(state), known);
    expect(back?.columns[0]?.slots[0]?.kind).toBe("empty");
  });

  it("saves a Memory slot as an empty one: the document carries no workspace for it (FUG-210)", () => {
    const state = createInitialSlotGrid("1-up", [{ kind: "memory", title: "Memory · fugue", workspaceId: "ws1" }]);
    expect(JSON.parse(encodeLayout(state)).columns[0].slots).toEqual([{ kind: "empty" }]);
  });

  it("drops a session that no longer exists and keeps the slot as an empty one", () => {
    const back = decodeLayout(encodeLayout(grid()), new Set(["s2"]));
    const kinds = listSlots(back as SlotGridState).map((p) => `${p.pane.kind}:${p.pane.sessionId ?? ""}`);
    expect(kinds).toEqual(["empty:", "session:s2", "inbox:"]);
  });

  it("keeps every session when the session list is unknown", () => {
    const back = decodeLayout(encodeLayout(grid()), null);
    expect(
      listSlots(back as SlotGridState)
        .filter((p) => p.pane.sessionId)
        .map((p) => p.pane.sessionId),
    ).toEqual(["s1", "s2"]);
  });

  it.each([
    ["no text", null],
    ["empty text", ""],
    ["text that is not JSON", "{not json"],
    ["a JSON array", "[]"],
    ["a JSON string", '"layout"'],
    ["no version", '{"columns":[{"weight":1,"slots":[{"kind":"empty"}]}]}'],
    ["a newer version", '{"schema_version":2,"columns":[{"weight":1,"slots":[{"kind":"empty"}]}]}'],
    ["a version that is not a number", '{"schema_version":"1","columns":[{"weight":1,"slots":[{"kind":"empty"}]}]}'],
    ["no columns", '{"schema_version":1,"columns":[]}'],
    ["four columns", JSON.stringify({ schema_version: 1, columns: Array.from({ length: 4 }, () => ({ weight: 1, slots: [{ kind: "empty" }] })) })],
    ["three rows", JSON.stringify({ schema_version: 1, columns: [{ weight: 1, slots: [{ kind: "empty" }, { kind: "empty" }, { kind: "empty" }] }] })],
    ["an unknown slot kind", '{"schema_version":1,"columns":[{"weight":1,"slots":[{"kind":"terminal"}]}]}'],
    ["a slot that is not an object", '{"schema_version":1,"columns":[{"weight":1,"slots":["empty"]}]}'],
    ["a column without slots", '{"schema_version":1,"columns":[{"weight":1}]}'],
  ])("gives null, so the default is used, for %s", (_name, text) => {
    expect(decodeLayout(text, known)).toBeNull();
  });

  it("repairs what it can: a bad weight becomes 1 and a bad active index the first slot", () => {
    const text =
      '{"schema_version":1,"columns":[{"weight":-3,"slots":[{"kind":"empty"}]},{"weight":"wide","slots":[{"kind":"inbox"}]}],"active":9,"maximized":"x"}';
    const back = decodeLayout(text, known);
    expect(back?.columns.map((c) => c.widthWeight)).toEqual([1, 1]);
    expect(back?.activeSlotId).toBe("slot-1");
    expect(back?.maximizedSlotId).toBeNull();
  });

  it("keeps a layout well under the host's 64 KiB limit", () => {
    expect(new TextEncoder().encode(encodeLayout(grid())).byteLength).toBeLessThan(2048);
  });
});

describe("the sidebar's remembered folds in the layout document (FUG-216)", () => {
  it("round-trips the open folds and the opened sessions beside the grid", () => {
    const text = encodeLayout(grid(), { foldOpen: ["ws1"], seen: ["s9"], collapsed: ["ws1/b:main"] });
    expect(decodeSidebarPrefs(text)).toEqual({ foldOpen: ["ws1"], seen: ["s9"], collapsed: ["ws1/b:main"] });
    expect(decodeLayout(text, known)).not.toBeNull();
  });

  it("reads a layout saved before the sidebar was remembered, and bad text, as nothing remembered", () => {
    const old = JSON.stringify({ schema_version: 1, columns: [{ weight: 1, slots: [{ kind: "empty" }] }], active: 0, maximized: null });
    for (const text of [old, "", null, "{", '{"sidebar":[]}']) expect(decodeSidebarPrefs(text)).toEqual({ foldOpen: [], seen: [], collapsed: [] });
  });

  it("keeps only string ids", () => {
    expect(decodeSidebarPrefs('{"sidebar":{"fold_open":["a",1,""],"seen":"x"}}')).toEqual({ foldOpen: ["a"], seen: [], collapsed: [] });
  });
});
