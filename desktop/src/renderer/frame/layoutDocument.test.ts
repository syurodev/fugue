import { describe, expect, it } from "vitest";
import { decodeLayout, decodeSidebarPrefs, decodeSidebarWidth, encodeLayout, LAYOUT_SCHEMA_VERSION } from "./layoutDocument";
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

describe("File slots in the layout (FUG-265, FE-07)", () => {
  const filePane = {
    kind: "file" as const,
    title: "File",
    sessionId: "s1",
    workspaceId: "ws1",
    files: [
      { path: "internal/git/guard.go", line: 41, lineEnd: 45, caret: 812, scrollTop: 340, diff: "@@ -1 +1 @@\n-secret body" },
      { path: "~/notes/todo.md" },
    ],
    activeFile: "~/notes/todo.md",
  };

  it("saves the tabs with their caret and scroll, and never the text or a diff", () => {
    const text = encodeLayout(createInitialSlotGrid("1-up", [filePane]));
    expect(JSON.parse(text).columns[0].slots[0]).toEqual({
      kind: "file",
      session_id: "s1",
      workspace_id: "ws1",
      files: [{ path: "internal/git/guard.go", line: 41, line_end: 45, caret: 812, scroll: 340 }, { path: "~/notes/todo.md" }],
      active_file: "~/notes/todo.md",
    });
    expect(text).not.toContain("secret body");
  });

  it("restores the slot with its tabs, caret and scroll", () => {
    const back = decodeLayout(encodeLayout(createInitialSlotGrid("1-up", [filePane])), known);
    const pane = listSlots(back as SlotGridState)[0]?.pane;
    expect(pane).toMatchObject({
      kind: "file",
      sessionId: "s1",
      workspaceId: "ws1",
      activeFile: "~/notes/todo.md",
      files: [{ path: "internal/git/guard.go", line: 41, lineEnd: 45, caret: 812, scrollTop: 340 }, { path: "~/notes/todo.md" }],
    });
  });

  it("saves a File slot with neither a session nor a workspace, or with no tab, as an empty one, and drops one whose session is gone", () => {
    expect(JSON.parse(encodeLayout(createInitialSlotGrid("1-up", [{ ...filePane, sessionId: undefined, workspaceId: undefined }]))).columns[0].slots).toEqual([
      { kind: "empty" },
    ]);
    expect(JSON.parse(encodeLayout(createInitialSlotGrid("1-up", [{ ...filePane, files: [] }]))).columns[0].slots).toEqual([{ kind: "empty" }]);
    const back = decodeLayout(encodeLayout(createInitialSlotGrid("1-up", [filePane])), new Set(["s2"]));
    expect(listSlots(back as SlotGridState)[0]?.pane.kind).toBe("empty");
  });

  it("keeps what a .sql tab runs against, ids only, and drops a choice that is not two strings (FUG-293)", () => {
    const withSql = {
      ...filePane,
      files: [{ path: "queries/orders-1.sql", sql: { connectionId: "db-orders", schema: "public" } }, { path: "b.sql" }],
      activeFile: "b.sql",
    };
    const text = encodeLayout(createInitialSlotGrid("1-up", [withSql]));
    expect(JSON.parse(text).columns[0].slots[0].files).toEqual([
      { path: "queries/orders-1.sql", sql: { connection_id: "db-orders", schema: "public" } },
      { path: "b.sql" },
    ]);
    const back = listSlots(decodeLayout(text, known) as SlotGridState)[0]?.pane;
    expect(back?.files).toEqual([{ path: "queries/orders-1.sql", sql: { connectionId: "db-orders", schema: "public" } }, { path: "b.sql" }]);
    const doc = {
      schema_version: LAYOUT_SCHEMA_VERSION,
      columns: [
        {
          weight: 1,
          slots: [
            {
              kind: "file",
              session_id: "s1",
              files: [
                { path: "a.sql", sql: { connection_id: 4 } },
                { path: "b.sql", sql: { connection_id: "" } },
                { path: "c.sql", sql: { connection_id: "x", schema: 9 } },
              ],
            },
          ],
        },
      ],
      active: 0,
      maximized: null,
    };
    const pane = listSlots(decodeLayout(JSON.stringify(doc), known) as SlotGridState)[0]?.pane;
    expect(pane?.files).toEqual([{ path: "a.sql" }, { path: "b.sql" }, { path: "c.sql", sql: { connectionId: "x", schema: "" } }]);
  });

  it("keeps a File slot with no session when it knows its workspace and root: a new .sql file from the Database tree (FUG-293)", () => {
    const sessionless = {
      kind: "file" as const,
      title: "File",
      workspaceId: "ws1",
      rootName: "main",
      files: [{ path: "queries/a-1.sql" }],
      activeFile: "queries/a-1.sql",
    };
    const text = encodeLayout(createInitialSlotGrid("1-up", [sessionless]));
    expect(JSON.parse(text).columns[0].slots[0]).toEqual({
      kind: "file",
      workspace_id: "ws1",
      root_name: "main",
      files: [{ path: "queries/a-1.sql" }],
      active_file: "queries/a-1.sql",
    });
    const back = listSlots(decodeLayout(text, new Set(["s9"])) as SlotGridState)[0]?.pane;
    expect(back).toMatchObject({ kind: "file", workspaceId: "ws1", rootName: "main", files: [{ path: "queries/a-1.sql" }] });
    expect(back?.sessionId).toBeUndefined();
  });

  it("ignores tabs that are not a path and numbers that are not positive", () => {
    const doc = {
      schema_version: LAYOUT_SCHEMA_VERSION,
      columns: [{ weight: 1, slots: [{ kind: "file", session_id: "s1", files: [{ path: "" }, { nope: 1 }, { path: "a.go", caret: -4, scroll: "x" }] }] }],
      active: 0,
      maximized: null,
    };
    const pane = listSlots(decodeLayout(JSON.stringify(doc), known) as SlotGridState)[0]?.pane;
    expect(pane?.files).toEqual([{ path: "a.go" }]);
  });
});

describe("sizes in the layout document (FUG-320)", () => {
  const sized = (): SlotGridState => {
    const state = slotGridReducer(grid(), { type: "resize_columns", index: 0, weights: [1.6, 0.4] });
    return slotGridReducer(state, { type: "resize_rows", colIndex: 0, row: 0, weights: [1.5, 0.5] });
  };

  it("round-trips the column weights, the row weights and the sidebar width", () => {
    const text = encodeLayout(sized(), undefined, 340);
    const back = decodeLayout(text, known);
    expect(back?.columns.map((c) => c.widthWeight)).toEqual([1.6, 0.4]);
    expect(back?.columns[0]?.heightWeights).toEqual([1.5, 0.5]);
    expect(back?.columns[1]?.heightWeights).toBeUndefined();
    expect(decodeSidebarWidth(text)).toBe(340);
  });

  it("saves a row weight only on a resized row, as a number next to the slot", () => {
    const doc = JSON.parse(encodeLayout(sized()));
    expect(doc.columns[0].slots.map((s: { height_weight?: number }) => s.height_weight)).toEqual([1.5, 0.5]);
    expect("height_weight" in doc.columns[1].slots[0]).toBe(false);
    expect("height_weight" in JSON.parse(encodeLayout(grid())).columns[0].slots[0]).toBe(false);
  });

  it("opens a layout saved without the new fields at the defaults", () => {
    const old = JSON.stringify({
      schema_version: 1,
      columns: [
        { weight: 1.25, slots: [{ kind: "inbox" }, { kind: "tasks" }] },
        { weight: 1, slots: [{ kind: "settings" }] },
      ],
      active: 0,
      maximized: null,
    });
    const back = decodeLayout(old, known);
    expect(back?.columns.map((c) => c.widthWeight)).toEqual([1.25, 1]);
    expect(back?.columns.every((c) => c.heightWeights === undefined)).toBe(true);
    expect(decodeSidebarWidth(old)).toBe(260);
  });

  it("falls back to equal rows and the default width for values that are not usable", () => {
    const bad = JSON.stringify({
      schema_version: 1,
      sidebar_width: "wide",
      columns: [
        {
          weight: 1,
          slots: [
            { kind: "inbox", height_weight: -2 },
            { kind: "tasks", height_weight: "x" },
          ],
        },
      ],
      active: 0,
      maximized: null,
    });
    expect(decodeLayout(bad, known)?.columns[0]?.heightWeights).toBeUndefined();
    expect(decodeSidebarWidth(bad)).toBe(260);
    for (const text of [null, "", "{", "[]"]) expect(decodeSidebarWidth(text)).toBe(260);
  });

  it("keeps a saved sidebar width inside 200 to 480", () => {
    expect(decodeSidebarWidth('{"sidebar_width":50}')).toBe(200);
    expect(decodeSidebarWidth('{"sidebar_width":5000}')).toBe(480);
    expect(JSON.parse(encodeLayout(grid(), undefined, 9999)).sidebar_width).toBe(480);
  });

  it("clamps hostile saved weights, and ignores a height weight on a single row", () => {
    const hostile = JSON.stringify({
      schema_version: 1,
      columns: [
        {
          weight: 1e-300,
          slots: [
            { kind: "inbox", height_weight: 1e308 },
            { kind: "tasks", height_weight: 0.001 },
          ],
        },
        { weight: 1e308, slots: [{ kind: "settings", height_weight: 3 }] },
      ],
      active: 0,
      maximized: null,
    });
    const back = decodeLayout(hostile, known);
    expect(back?.columns.map((c) => c.widthWeight)).toEqual([0.05, 20]);
    expect(back?.columns[0]?.heightWeights).toEqual([20, 0.05]);
    expect(back?.columns[1]?.heightWeights).toBeUndefined();
  });

  it("does not write a height weight left on a column that is down to one row", () => {
    const state = slotGridReducer(grid(), { type: "resize_rows", colIndex: 0, row: 0, weights: [1.5, 0.5] });
    const stale: SlotGridState = { ...state, columns: state.columns.map((c, i) => (i === 1 ? { ...c, heightWeights: [2] } : c)) };
    const doc = JSON.parse(encodeLayout(stale));
    expect("height_weight" in doc.columns[1].slots[0]).toBe(false);
  });
});
