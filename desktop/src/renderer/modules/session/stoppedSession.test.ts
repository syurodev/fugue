import { createRouterTransport } from "@connectrpc/connect";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { createHostData, type HostDataOptions, HostDataProvider } from "../../data";
import { StoppedSessionBanner } from "./StoppedSessionBanner";
import { isStopped, lockedComposerText, stoppedSessionNotice } from "./stoppedSession";

const NOOP_MANAGER = {
  addTopic: () => undefined,
  onTopicUpdate: () => () => undefined,
  onStateChange: () => () => undefined,
  forgetCursors: () => undefined,
} as unknown as HostDataOptions["manager"];

/** A data layer over an empty host, so the banner's action hooks have a home in a static render. */
function createTestHostData() {
  return createHostData({ transport: createRouterTransport(() => {}), manager: NOOP_MANAGER });
}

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

describe("StoppedSessionBanner markup (FUG-196)", () => {
  const renderBanner = (session: Parameters<typeof StoppedSessionBanner>[0]["session"]) =>
    renderToStaticMarkup(
      createElement(HostDataProvider, { data: createTestHostData() }, createElement(StoppedSessionBanner, { session, onNewSession: () => undefined })),
    );

  it("draws one bordered warning card with its own surface, never transparent over content", () => {
    const html = renderBanner({ sessionId: "s1", state: "closed", closeReason: "vendor_exit", resumable: false, resumeBlock: "no_handle" });
    expect(html).toContain('data-testid="stopped-session-banner"');
    expect(html).toContain('data-testid="stopped-session-reason"');
    expect(html).toContain("The vendor process exited on its own.");
    expect(html).toMatch(/border-status-warning/);
    expect(html).toMatch(/bg-tone-warning-bg/);
    expect(html).not.toContain("absolute");
    expect(html).not.toContain("-mt-");
  });

  it("offers Resume only when the host says the session can resume, and Close only for a detached one", () => {
    const resumable = renderBanner({ sessionId: "s1", state: "closed", closeReason: "user_request", resumable: true, resumeBlock: "" });
    expect(resumable).toContain('data-testid="stopped-resume-btn"');
    expect(resumable).toContain('data-testid="stopped-new-session-btn"');
    expect(resumable).not.toContain('data-testid="stopped-close-btn"');

    const detached = renderBanner({ sessionId: "s1", state: "detached", closeReason: "", resumable: true, resumeBlock: "" });
    expect(detached).toContain('data-testid="stopped-close-btn"');
  });
});
