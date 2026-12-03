// What the banner and the composer say about a session whose process has
// stopped (vendor-runtime §10.1). Pure: the reason texts are fixed here, and
// nothing the vendor sent is read, because every string from a vendor is data
// to show, never text to act on.

/** The states whose process is gone: the session is `detached` or `closed`. */
const STOPPED_STATES: ReadonlySet<string> = new Set(["detached", "closed"]);

export function isStopped(state: string): boolean {
  return STOPPED_STATES.has(state);
}

export interface StoppedSessionInput {
  readonly state: string;
  /** The host's `close_reason`; empty for a detached session. */
  readonly closeReason: string;
  readonly resumable: boolean;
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

const NEXT_RESUMABLE = "Resume continues the same conversation with the vendor's own resume. No earlier turn runs again.";

// The host's `resumable` flag does not say which of its conditions failed, so
// the text names the two a user can act on (the vendor has not reported a
// session id, or the previous process may still be running) without claiming one.
const NEXT_BLOCKED =
  "It cannot be resumed: the vendor has not reported a session id for it, or its previous process may still be running. Restart the Fugue host if you expect the second, otherwise start a new session.";

/** The banner text of a stopped session. */
export function stoppedSessionNotice({ state, closeReason, resumable }: StoppedSessionInput): StoppedSessionNotice {
  const closed = state === "closed";
  return {
    title: closed ? "Session closed" : "Session detached",
    reason: closed ? (CLOSE_REASONS[closeReason] ?? "This session is closed.") : "The host restarted while this session ran.",
    next: resumable ? NEXT_RESUMABLE : NEXT_BLOCKED,
  };
}

/** The line above a locked composer: it points at the way out instead of ending there. */
export function lockedComposerText(resumable: boolean): string {
  return resumable ? "Resume this session above to keep writing." : "This session cannot continue. Start a new session above.";
}
