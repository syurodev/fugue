import { describe, expect, it } from "vitest";
import type { NewPaneInput } from "../slot";
import { createInitialSlotGrid, listSlots, openAgentScreen, openAgentScreenFromChip, slotGridReducer } from "./slotGridModel";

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

  it("blocks when a slot is maximized and it is not the screen's own, even if the screen is open in another slot", () => {
    const grid = createInitialSlotGrid("2-up", [SESSION, SSH]);
    // The session slot is maximized: the SSH slot is hidden behind it, so the request is not "shown".
    const maximized = slotGridReducer(grid, { type: "toggle_maximize", slotId: grid.activeSlotId });
    expect(openAgentScreen(maximized, SSH).outcome).toBe("blocked");
    // When the screen's own slot is the maximized one, it is in view.
    const own = listSlots(grid).find((p) => p.pane.kind === "ssh");
    const ownMaximized = slotGridReducer(grid, { type: "toggle_maximize", slotId: own?.pane.id ?? "" });
    expect(openAgentScreen(ownMaximized, SSH).outcome).toBe("shown");
  });
});

describe("the chip's Open never replaces the slot the user is in (agent-ui §7)", () => {
  it("restores a maximized slot and opens beside it, keeping the session slot and the active slot", () => {
    const grid = createInitialSlotGrid("2-up", [SESSION, { kind: "inbox", title: "Inbox" }]);
    const maximized = slotGridReducer(grid, { type: "toggle_maximize", slotId: grid.activeSlotId });
    const { state, outcome } = openAgentScreenFromChip(maximized, SSH);
    expect(outcome).toBe("opened");
    expect(state.maximizedSlotId).toBeNull();
    expect(state.activeSlotId).toBe(grid.activeSlotId);
    const kinds = listSlots(state).map((p) => p.pane.kind);
    expect(kinds).toContain("session");
    expect(kinds).toContain("ssh");
  });

  it("with a full grid, takes a view with nothing to lose and never the session or the active slot", () => {
    let grid = createInitialSlotGrid("2x2", [
      SESSION,
      { kind: "inbox", title: "Inbox" },
      { kind: "tasks", title: "Teams" },
      { kind: "accounts", title: "Accounts" },
    ]);
    for (let n = 0; n < 20; n++) {
      const next = openAgentScreen(grid, { ...SSH, workspaceId: `ws-${n}` });
      if (next.outcome === "blocked") break;
      grid = next.state;
    }
    const result = openAgentScreenFromChip(grid, { ...SSH, workspaceId: "ws-new" });
    expect(result.outcome).toBe("opened");
    expect(result.state.activeSlotId).toBe(grid.activeSlotId);
    expect(listSlots(result.state).filter((p) => p.pane.kind === "session")).toHaveLength(1);
    expect(listSlots(result.state).find((p) => p.pane.id === grid.activeSlotId)?.pane.kind).toBe("session");
  });

  it("stays blocked, and changes nothing, when every other slot holds a session or a form", () => {
    let grid = createInitialSlotGrid("2x2", [
      SESSION,
      { ...SSH, workspaceId: "ws-a" },
      { kind: "file", title: "File", sessionId: "s-1" },
      { kind: "subagents", title: "Subagents" },
    ]);
    for (let n = 0; n < 20; n++) {
      const next = openAgentScreen(grid, { ...SSH, workspaceId: `ws-x${n}` });
      if (next.outcome === "blocked") break;
      grid = next.state;
    }
    const result = openAgentScreenFromChip(grid, { ...SSH, workspaceId: "ws-new" });
    expect(result.outcome).toBe("blocked");
    expect(result.state).toBe(grid);
  });
});
