import { describe, expect, it } from "vitest";
import type { NewPaneInput } from "../slot";
import { createInitialSlotGrid, listSlots, openAgentScreen, slotGridReducer } from "./slotGridModel";

const SESSION: NewPaneInput = { kind: "session", title: "Claude", sessionId: "s-1", workspaceId: "ws-1" };
const SSH: NewPaneInput = { kind: "ssh", title: "SSH configurations", workspaceId: "ws-1" };

describe("opening a screen an agent asked for (agent-ui §7, UIA-T03)", () => {
  it("opens beside the active slot and leaves the active slot, and so the keyboard focus, where it is", () => {
    const grid = createInitialSlotGrid("1-up", [SESSION]);
    const { state, outcome } = openAgentScreen(grid, SSH);
    expect(outcome).toBe("opened");
    expect(state.activeSlotId).toBe(grid.activeSlotId);
    expect(listSlots(state).map((p) => p.pane.kind)).toEqual(["session", "ssh"]);
    expect(slotGridReducer(grid, { type: "open_agent", pane: SSH })).toEqual(state);
  });

  it("keeps the session slot as it is: nothing is replaced", () => {
    const grid = createInitialSlotGrid("2-up", [SESSION, { kind: "inbox", title: "Inbox" }]);
    const { state } = openAgentScreen(grid, SSH);
    expect(listSlots(state).map((p) => p.pane)).toContainEqual(expect.objectContaining({ kind: "session", sessionId: "s-1" }));
    expect(listSlots(state).filter((p) => p.pane.kind === "inbox")).toHaveLength(1);
  });

  it("reuses a slot that already shows the screen for the workspace, without moving anything", () => {
    const grid = createInitialSlotGrid("2-up", [SESSION, SSH]);
    const { state, outcome } = openAgentScreen(grid, SSH);
    expect(outcome).toBe("shown");
    expect(state).toBe(grid);
  });

  it("opens beside when the screen of another workspace is open, so that form is not taken over", () => {
    const grid = createInitialSlotGrid("2-up", [SESSION, { ...SSH, workspaceId: "ws-2" }]);
    const { state, outcome } = openAgentScreen(grid, SSH);
    expect(outcome).toBe("opened");
    expect(listSlots(state).filter((p) => p.pane.kind === "ssh")).toHaveLength(2);
  });

  it("is blocked, and changes nothing, while a slot is maximized", () => {
    const grid = { ...createInitialSlotGrid("2-up", [SESSION, { kind: "inbox", title: "Inbox" }]) };
    const maximized = slotGridReducer(grid, { type: "toggle_maximize", slotId: grid.activeSlotId });
    const { state, outcome } = openAgentScreen(maximized, SSH);
    expect(outcome).toBe("blocked");
    expect(state).toBe(maximized);
  });

  it("is blocked, and changes nothing, once the grid has no room left", () => {
    let grid = createInitialSlotGrid("2x2", [
      SESSION,
      { kind: "inbox", title: "Inbox" },
      { kind: "tasks", title: "Teams" },
      { kind: "accounts", title: "Accounts" },
    ]);
    for (let n = 0; n < 20; n++) {
      const next = openAgentScreen(grid, { ...SSH, workspaceId: `ws-${n}` });
      if (next.outcome === "blocked") {
        expect(next.state).toBe(grid);
        expect(next.state.activeSlotId).toBe(grid.activeSlotId);
        return;
      }
      grid = next.state;
    }
    throw new Error("the grid never filled up");
  });

  it("opens when the grid has an empty slot, leaving the active slot alone", () => {
    const full = createInitialSlotGrid("2x2", [SESSION, { kind: "inbox", title: "Inbox" }, { kind: "tasks", title: "Teams" }]);
    const { state, outcome } = openAgentScreen(full, SSH);
    expect(outcome).toBe("opened");
    expect(state.activeSlotId).toBe(full.activeSlotId);
    expect(listSlots(state).some((p) => p.pane.kind === "ssh")).toBe(true);
  });
});
