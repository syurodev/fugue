import { describe, expect, it } from "vitest";
import { isStopped, lockedComposerText, stoppedSessionNotice } from "./stoppedSession";

describe("stoppedSessionNotice (FUG-170)", () => {
  it.each([
    ["user_request", "You closed this session."],
    ["vendor_exit", "The vendor process exited on its own."],
    ["host_stop", "The Fugue host stopped this session."],
    ["actor_failure", "The session stopped after an internal error."],
    ["", "This session is closed."],
    ["something-a-newer-host-says", "This session is closed."],
  ])("names why a closed session stopped for close_reason %j", (closeReason, reason) => {
    const notice = stoppedSessionNotice({ state: "closed", closeReason, resumable: true });
    expect(notice.title).toBe("Session closed");
    expect(notice.reason).toBe(reason);
  });

  it("never shows text the host sent as the close reason", () => {
    const notice = stoppedSessionNotice({ state: "closed", closeReason: "<script>alert(1)</script>", resumable: false });
    expect(notice.reason).toBe("This session is closed.");
  });

  it("reads a detached session as a host restart", () => {
    const notice = stoppedSessionNotice({ state: "detached", closeReason: "", resumable: true });
    expect(notice.title).toBe("Session detached");
    expect(notice.reason).toBe("The host restarted while this session ran.");
  });

  it("says what Resume does when the session is resumable", () => {
    const notice = stoppedSessionNotice({ state: "closed", closeReason: "user_request", resumable: true });
    expect(notice.next).toContain("Resume continues the same conversation");
    expect(notice.next).toContain("No earlier turn runs again");
  });

  it("says why it cannot resume, and what to do, when it is not resumable", () => {
    const notice = stoppedSessionNotice({ state: "closed", closeReason: "host_stop", resumable: false });
    expect(notice.next).toContain("has not reported a session id");
    expect(notice.next).toContain("previous process may still be running");
    expect(notice.next).toContain("Restart the Fugue host");
    expect(notice.next).toContain("start a new session");
  });
});

describe("composer lock (FUG-170)", () => {
  it("locks for exactly the detached and closed states", () => {
    expect(["detached", "closed"].every(isStopped)).toBe(true);
    expect(["starting", "ready", "running", "awaiting_approval", "waiting", ""].some(isStopped)).toBe(false);
  });

  it("points at Resume when it can work and at a new session when it cannot", () => {
    expect(lockedComposerText(true)).toBe("Resume this session above to keep writing.");
    expect(lockedComposerText(false)).toBe("This session cannot continue. Start a new session above.");
  });
});
