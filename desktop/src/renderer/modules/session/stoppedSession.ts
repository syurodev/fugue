// What the banner and the composer say about a session whose process has
// stopped (vendor-runtime §10.1). Pure: the reason texts are fixed here, and
// nothing the vendor sent is read, because every string from a vendor is data
// to show, never text to act on.

import type { VendorSessionVM } from "../../data";

/** The states whose process is gone: the session is `detached` or `closed`. */
const STOPPED_STATES: ReadonlySet<string> = new Set(["detached", "closed"]);

export function isStopped(state: string): boolean {
  return STOPPED_STATES.has(state);
}

/**
 * Whether Send on this stopped session resumes it: the host says it can resume, and it is not a team member's session,
 * which keeps following orchestration (FUG-214).
 */
export function sendResumes(session: Pick<VendorSessionVM, "sessionId" | "resumable" | "teamId" | "leadSessionId">): boolean {
  return session.resumable && (session.teamId === "" || session.leadSessionId === session.sessionId);
}

export interface StoppedSessionInput {
  readonly state: string;
  /** The host's `close_reason`; empty for a detached session. */
  readonly closeReason: string;
  readonly resumable: boolean;
  /** The host's `resume_block`: why it cannot resume. */
  readonly resumeBlock: string;
  /** The host's `last_turn_unknown`: the stop came mid-turn, so that turn may not have finished. */
  readonly lastTurnUnknown?: boolean;
  /** The code of the `vendor_exit` notice in the transcript; undefined when the notice is not there or its content is locked. */
  readonly exitCode?: number;
  /** The vendor's display name, for "<Vendor> exited (code N)". */
  readonly vendorLabel?: string;
}

export interface StoppedSessionNotice {
  readonly title: string;
  /** Why the session stopped. */
  readonly reason: string;
  /** What to do next: resume, or why only a new session is left. */
  readonly next: string;
}

const CLOSE_REASONS: Readonly<Record<string, string>> = {
  user_request: "You closed this session.",
  vendor_exit: "The vendor process exited on its own.",
  host_stop: "The Fugue host stopped this session.",
  actor_failure: "The session stopped after an internal error.",
};

const NEXT_RESUMABLE = "Send or Resume continues the same conversation with the vendor's own resume. No earlier turn runs again.";
const UNKNOWN_TURN_NOTE = "The last turn may not have finished.";

/** The hint above the composer of a session that stopped without trouble: typing does nothing, Send resumes. */
export const QUIET_STOP_HINT = "Paused · sending resumes this session";
export const RESUMING_HINT = "Resuming this session…";

const NEXT_BLOCKED: Readonly<Record<string, string>> = {
  no_handle: "The vendor has not reported a session id for this session, so it cannot be resumed. Start a new session.",
  vendor_cannot: "This vendor cannot resume a session. Start a new session.",
  stop_unproved: "The previous process may still be running on this conversation. Restart the Fugue host, then Resume.",
};
const NEXT_BLOCKED_OTHER = "This session cannot be resumed. Start a new session.";

const LOCKED_BLOCKED: Readonly<Record<string, string>> = {
  no_handle: "This session cannot continue: the vendor reported no session id. Start a new session above.",
  vendor_cannot: "This session cannot continue: this vendor cannot resume. Start a new session above.",
  stop_unproved: "Restart the Fugue host, then resume this session above.",
};

/**
 * Whether a stop needs the user's eye (vendor-runtime §10.1). A pure table: the host's quiet stops (`host_stop`,
 * `user_request`, a clean `vendor_exit`) show nothing, because Send resumes them. Anything else shows the banner. With no
 * exit code to read, a `vendor_exit` cannot be proved clean, so it is shown.
 */
export function stopNeedsBanner({ state, closeReason, resumeBlock, lastTurnUnknown = false, exitCode }: StoppedSessionInput): boolean {
  if (resumeBlock !== "" || lastTurnUnknown || state === "detached") return true;
  switch (closeReason) {
    case "host_stop":
    case "user_request":
      return false;
    case "vendor_exit":
      return exitCode !== 0;
    default:
      return true;
  }
}

/** The banner text of a stopped session. Only fixed text: the host's codes pick it, nothing they carry is shown. */
export function stoppedSessionNotice(input: StoppedSessionInput): StoppedSessionNotice {
  const { state, closeReason, resumable, resumeBlock, lastTurnUnknown = false, exitCode, vendorLabel } = input;
  const closed = state === "closed";
  let reason = closed ? (CLOSE_REASONS[closeReason] ?? "This session is closed.") : "The host restarted while this session ran.";
  if (closed && closeReason === "vendor_exit" && exitCode !== undefined) reason = `${vendorLabel ?? "The vendor"} exited (code ${exitCode}).`;
  if (lastTurnUnknown) reason = `${reason} ${UNKNOWN_TURN_NOTE}`;
  return {
    title: closed ? "Session closed" : "Session detached",
    reason,
    next: resumable ? NEXT_RESUMABLE : (NEXT_BLOCKED[resumeBlock] ?? NEXT_BLOCKED_OTHER),
  };
}

/** The line above a composer that cannot send: it points at the way out instead of ending there. Send resumes a resumable session, so only a blocked one is locked. */
export function lockedComposerText(resumeBlock: string): string {
  return LOCKED_BLOCKED[resumeBlock] ?? "This session cannot continue. Start a new session above.";
}
