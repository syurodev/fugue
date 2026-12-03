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
    const notice = stoppedSessionNotice({ state: "closed", closeReason, resumable: true, resumeBlock: "" });
    expect(notice.title).toBe("Session closed");
    expect(notice.reason).toBe(reason);
  });

  it("never shows text the host sent as the close reason", () => {
    const notice = stoppedSessionNotice({ state: "closed", closeReason: "<script>alert(1)</script>", resumable: false, resumeBlock: "<b>x</b>" });
    expect(notice.reason).toBe("This session is closed.");
  });

  it("reads a detached session as a host restart", () => {
    const notice = stoppedSessionNotice({ state: "detached", closeReason: "", resumable: true, resumeBlock: "" });
    expect(notice.title).toBe("Session detached");
    expect(notice.reason).toBe("The host restarted while this session ran.");
  });

  it("says what Resume does when the session is resumable", () => {
    const notice = stoppedSessionNotice({ state: "closed", closeReason: "user_request", resumable: true, resumeBlock: "" });
    expect(notice.next).toContain("Resume continues the same conversation");
    expect(notice.next).toContain("No earlier turn runs again");
  });

  it.each([
    ["no_handle", "has not reported a session id", "Start a new session."],
    ["vendor_cannot", "This vendor cannot resume a session", "Start a new session."],
    ["stop_unproved", "previous process may still be running", "Restart the Fugue host, then Resume."],
    ["", "This session cannot be resumed", "Start a new session."],
    ["a-newer-host-code", "This session cannot be resumed", "Start a new session."],
  ])("explains resume_block %j when it cannot resume", (resumeBlock, said, todo) => {
    const notice = stoppedSessionNotice({ state: "closed", closeReason: "host_stop", resumable: false, resumeBlock });
    expect(notice.next).toContain(said);
    expect(notice.next).toContain(todo);
  });
});

describe("composer lock (FUG-170)", () => {
  it("locks for exactly the detached and closed states", () => {
    expect(["detached", "closed"].every(isStopped)).toBe(true);
    expect(["starting", "ready", "running", "awaiting_approval", "waiting", ""].some(isStopped)).toBe(false);
  });

  it("points at Resume when it can work", () => {
    expect(lockedComposerText(true, "")).toBe("Resume this session above to keep writing.");
  });

  it.each([
    ["no_handle", "the vendor reported no session id"],
    ["vendor_cannot", "this vendor cannot resume"],
    ["stop_unproved", "Restart the Fugue host, then resume"],
    ["", "Start a new session above"],
  ])("follows resume_block %j when it cannot", (resumeBlock, said) => {
    expect(lockedComposerText(false, resumeBlock)).toContain(said);
  });
});
