// Tests for CloseGuard (DA-07, DA-E08): asks before closing the last window
// while sessions or teams are running; closes cleanly when idle or secondary.

import { describe, expect, it } from "vitest";
import { CloseGuard, formatClosePrompt } from "./closeGuard";

describe("formatClosePrompt", () => {
  it("formats singular and plural counts for sessions and teams", () => {
    expect(formatClosePrompt({ activeSessions: 1, activeTeams: 0 }).title).toBe("1 session still running");
    expect(formatClosePrompt({ activeSessions: 2, activeTeams: 0 }).title).toBe("2 sessions still running");
    expect(formatClosePrompt({ activeSessions: 0, activeTeams: 1 }).title).toBe("1 team still running");
    expect(formatClosePrompt({ activeSessions: 1, activeTeams: 2 }).title).toBe("1 session and 2 teams still running");
  });
});

describe("CloseGuard", () => {
  it("allows secondary windows to close immediately without querying or confirming", async () => {
    const guard = new CloseGuard();
    let prevented = false;
    let queried = false;
    let prompted = false;

    const outcome = await guard.handleWindowClose({
      windowId: 2,
      windowCount: 2,
      preventDefault: () => {
        prevented = true;
      },
      closeWindow: () => undefined,
      queryActiveWork: async () => {
        queried = true;
        return { activeSessions: 1, activeTeams: 0 };
      },
      confirmDialog: async () => {
        prompted = true;
        return false;
      },
    });

    expect(outcome).toEqual({ action: "secondary_window" });
    expect(prevented).toBe(false);
    expect(queried).toBe(false);
    expect(prompted).toBe(false);
  });

  it("closes the last window cleanly without prompting when idle", async () => {
    const guard = new CloseGuard();
    let prevented = 0;
    let closed = 0;
    let prompted = 0;

    const first = await guard.handleWindowClose({
      windowId: 1,
      windowCount: 1,
      preventDefault: () => {
        prevented++;
      },
      closeWindow: () => {
        closed++;
      },
      queryActiveWork: async () => ({ activeSessions: 0, activeTeams: 0 }),
      confirmDialog: async () => {
        prompted++;
        return false;
      },
    });
    expect(first).toEqual({ action: "closed_idle" });
    expect(prevented).toBe(1);
    expect(closed).toBe(1);
    expect(prompted).toBe(0);

    // The armed re-close passes straight through without preventing default.
    const second = await guard.handleWindowClose({
      windowId: 1,
      windowCount: 1,
      preventDefault: () => {
        prevented++;
      },
      closeWindow: () => undefined,
      queryActiveWork: async () => ({ activeSessions: 0, activeTeams: 0 }),
      confirmDialog: async () => false,
    });
    expect(second).toEqual({ action: "already_armed" });
    expect(prevented).toBe(1);
  });

  it("asks before closing the last window when sessions or teams are active, and respects Cancel vs Confirm", async () => {
    const guard = new CloseGuard();
    let closed = 0;
    let cancelled = 0;
    const prompts: string[] = [];

    const cancelOutcome = await guard.handleWindowClose({
      windowId: 1,
      windowCount: 1,
      preventDefault: () => undefined,
      closeWindow: () => {
        closed++;
      },
      queryActiveWork: async () => ({ activeSessions: 2, activeTeams: 1 }),
      confirmDialog: async (p) => {
        prompts.push(p.title);
        return false;
      },
      onCancelled: () => {
        cancelled++;
      },
    });

    expect(cancelOutcome).toEqual({ action: "cancelled" });
    expect(prompts).toEqual(["2 sessions and 1 team still running"]);
    expect(closed).toBe(0);
    expect(cancelled).toBe(1);
    expect(guard.isArmed(1)).toBe(false);

    // Next close attempt asks again and confirms.
    const confirmOutcome = await guard.handleWindowClose({
      windowId: 1,
      windowCount: 1,
      preventDefault: () => undefined,
      closeWindow: () => {
        closed++;
      },
      queryActiveWork: async () => ({ activeSessions: 0, activeTeams: 1 }),
      confirmDialog: async (p) => {
        prompts.push(p.title);
        return true;
      },
    });
    expect(confirmOutcome).toEqual({ action: "closed_confirmed" });
    expect(prompts).toEqual(["2 sessions and 1 team still running", "1 team still running"]);
    expect(closed).toBe(1);
    expect(guard.isArmed(1)).toBe(true);

    const passThrough = await guard.handleWindowClose({
      windowId: 1,
      windowCount: 1,
      preventDefault: () => {
        throw new Error("should not prevent armed close");
      },
      closeWindow: () => undefined,
      queryActiveWork: async () => ({ activeSessions: 1, activeTeams: 1 }),
      confirmDialog: async () => false,
    });
    expect(passThrough).toEqual({ action: "already_armed" });
  });

  it("fails safe to clean close if querying active work throws", async () => {
    const guard = new CloseGuard();
    let closed = 0;
    const outcome = await guard.handleWindowClose({
      windowId: 1,
      windowCount: 1,
      preventDefault: () => undefined,
      closeWindow: () => {
        closed++;
      },
      queryActiveWork: async () => {
        throw new Error("timeout");
      },
      confirmDialog: async () => false,
    });
    expect(outcome).toEqual({ action: "closed_idle" });
    expect(closed).toBe(1);
  });
});
