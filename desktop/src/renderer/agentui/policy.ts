// When a draft may be written into the form that is open, and when the user is asked first (agent-ui UIA-09, UIA-15).

/** The form a draft would land in: nothing open, a new configuration, or a saved item. */
export type PrefillTarget = "none" | "new" | "existing";

export interface PrefillSituation {
  readonly target: PrefillTarget;
  /** The form holds changes the user has not saved. */
  readonly dirty: boolean;
  /** This session opened the saved item itself with `fugue_ui_open`. */
  readonly openedBySession: boolean;
}

/**
 * `apply`: write it. `ask`: show "Replace with the agent's draft?" first. Unsaved edits are never replaced silently, and
 * a saved item the user (or another session) opened is asked about even when it is clean, because an agent could
 * otherwise change an endpoint under a form the user is only reading.
 */
export function decidePrefill({ target, dirty, openedBySession }: PrefillSituation): "apply" | "ask" {
  if (target === "none") return "apply";
  if (target === "new") return dirty ? "ask" : "apply";
  return dirty || !openedBySession ? "ask" : "apply";
}
