import { describe, expect, it } from "vitest";
import type { NewPaneInput } from "../slot";
import { createInitialSlotGrid, listSlots, slotGridReducer } from "./slotGridModel";

const SESSION: NewPaneInput = { kind: "session", title: "Lead", sessionId: "sess-a", workspaceId: "ws-1" };
const subagents = (sessionId: string): NewPaneInput => ({ kind: "subagents", title: "Subagents", sessionId });
const open = (state: ReturnType<typeof createInitialSlotGrid>, pane: NewPaneInput, from = "slot-1") =>
  slotGridReducer(state, { type: "open_new_slot", slotId: from, pane });
const count = (state: ReturnType<typeof createInitialSlotGrid>, kind: string) => listSlots(state).filter((p) => p.pane.kind === kind).length;

describe("open_new_slot (FUG-324)", () => {
  it("opens beside the origin when nothing is open", () => {
    const next = open(createInitialSlotGrid("1-up", [SESSION]), subagents("sess-a"));
    expect(listSlots(next)).toHaveLength(2);
    expect(count(next, "subagents")).toBe(1);
    expect(next.activeSlotId).toBe("slot-2");
  });

  it("focuses the Subagents slot of the same session, no new slot", () => {
    const once = open(createInitialSlotGrid("1-up", [SESSION]), subagents("sess-a"));
    const twice = open({ ...once, activeSlotId: "slot-1" }, subagents("sess-a"));
    expect(listSlots(twice)).toHaveLength(2);
    expect(twice.activeSlotId).toBe("slot-2");
  });

  it("un-maximizes only when another slot is maximized", () => {
    const base = open(createInitialSlotGrid("1-up", [SESSION]), subagents("sess-a"));
    expect(open({ ...base, maximizedSlotId: "slot-1" }, subagents("sess-a")).maximizedSlotId).toBeNull();
    expect(open({ ...base, maximizedSlotId: "slot-2" }, subagents("sess-a")).maximizedSlotId).toBe("slot-2");
  });

  it("retargets the Subagents slot of another session in place", () => {
    const once = open(createInitialSlotGrid("1-up", [SESSION]), subagents("sess-a"));
    const next = open({ ...once, activeSlotId: "slot-1", maximizedSlotId: "slot-1" }, subagents("sess-b"));
    expect(listSlots(next)).toHaveLength(2);
    expect(next.columns[1]?.slots[0]).toMatchObject({ id: "slot-2", kind: "subagents", sessionId: "sess-b" });
    expect(next.activeSlotId).toBe("slot-2");
    expect(next.maximizedSlotId).toBeNull();
  });

  it("keeps the full-grid outcome: a new screen is dropped, a reusable one still focuses", () => {
    let full = createInitialSlotGrid("1-up", [SESSION]);
    for (let i = 0; i < 8; i++) {
      full = open(full, { kind: "ssh", title: `S${i}` }, "slot-1");
      full = slotGridReducer(full, { type: "split_slot", slotId: "slot-1", direction: "down", pane: { kind: "file", title: "F" } });
    }
    const size = listSlots(full).length;
    expect(size).toBe(6);
    expect(open(full, { kind: "inbox", title: "I" })).toBe(full);
    const withSub = slotGridReducer(full, { type: "open_in_slot", pane: subagents("sess-a"), targetSlotId: "slot-4" });
    const next = open(withSub, subagents("sess-a"));
    expect(listSlots(next)).toHaveLength(size);
    expect(next.activeSlotId).toBe("slot-4");
  });

  for (const kind of ["inbox", "tasks"] as const) {
    it(`${kind} is a singleton by kind`, () => {
      const once = open(createInitialSlotGrid("1-up", [SESSION]), { kind, title: "T" });
      const twice = open({ ...once, activeSlotId: "slot-1" }, { kind, title: "T2" });
      expect(count(twice, kind)).toBe(1);
      expect(listSlots(twice)).toHaveLength(2);
      expect(twice.activeSlotId).toBe("slot-2");
    });
  }

  it("workitems dedupes per item; the list is one screen", () => {
    const wi = (itemId?: string): NewPaneInput => ({ kind: "workitems", title: "W", itemId });
    let s = open(createInitialSlotGrid("1-up", [SESSION]), wi("i-1"));
    s = open({ ...s, activeSlotId: "slot-1" }, wi("i-1"));
    expect(count(s, "workitems")).toBe(1);
    s = open(s, wi("i-2"));
    expect(count(s, "workitems")).toBe(2);
    s = open(s, wi());
    s = open(s, wi());
    expect(count(s, "workitems")).toBe(3);
  });

  it("does not dedupe session, file, ssh, database or memory", () => {
    for (const kind of ["session", "file", "ssh", "database", "memory"] as const) {
      const once = open(createInitialSlotGrid("1-up", [SESSION]), { kind, title: "X" });
      const twice = open(once, { kind, title: "X" });
      expect(listSlots(twice).length).toBe(listSlots(once).length + 1);
    }
  });
});
