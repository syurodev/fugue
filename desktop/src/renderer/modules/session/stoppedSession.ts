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
  /** The host's `resume_block`: why it cannot resume. */
  readonly resumeBlock: string;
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

/** The banner text of a stopped session. Only fixed text: the host's codes pick it, nothing they carry is shown. */
export function stoppedSessionNotice({ state, closeReason, resumable, resumeBlock }: StoppedSessionInput): StoppedSessionNotice {
  const closed = state === "closed";
  return {
    title: closed ? "Session closed" : "Session detached",
    reason: closed ? (CLOSE_REASONS[closeReason] ?? "This session is closed.") : "The host restarted while this session ran.",
    next: resumable ? NEXT_RESUMABLE : (NEXT_BLOCKED[resumeBlock] ?? NEXT_BLOCKED_OTHER),
  };
}

/** The line above a locked composer: it points at the way out instead of ending there. */
export function lockedComposerText(resumable: boolean, resumeBlock: string): string {
  if (resumable) return "Resume this session above to keep writing.";
  return LOCKED_BLOCKED[resumeBlock] ?? "This session cannot continue. Start a new session above.";
}
