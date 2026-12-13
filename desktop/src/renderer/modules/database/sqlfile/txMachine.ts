// The transaction of a SQL file's session (FUG-293), as a small state machine. The host is the authority: it says whether the session holds an
// open transaction (for MySQL it infers that from the statements the session ran). The view only follows what the host last said, and never
// offers Commit or Rollback while a statement runs or when no transaction is open.

import { NO_TRANSACTION, type TxStateVM } from "../../../data";

export interface TxView {
  readonly state: TxStateVM;
  /** The transaction was lost with the session (the connection dropped): said once, and nothing was committed. */
  readonly lost: boolean;
}

export const NO_TX: TxView = { state: NO_TRANSACTION, lost: false };

export type TxEvent =
  /** The host answered: after a run, a commit, a rollback or a state read. */
  | { readonly type: "synced"; readonly state: TxStateVM }
  /** A statement was sent: the state is the one before it until the host answers. */
  | { readonly type: "run_started" }
  /** The session is gone (closed by the host, idle, or the connection dropped). */
  | { readonly type: "session_gone" }
  /** The user was told that the transaction was lost. */
  | { readonly type: "lost_seen" };

export function txReduce(view: TxView, event: TxEvent): TxView {
  switch (event.type) {
    case "synced":
      return { state: event.state, lost: false };
    case "run_started":
      return { ...view, state: { ...view.state, running: true } };
    case "session_gone":
      // Only a transaction that was open is "lost"; a session with none just ends.
      return { state: NO_TRANSACTION, lost: view.state.open || view.state.failed || view.lost };
    case "lost_seen":
      return { ...view, lost: false };
  }
}

export type TxIndicator = "none" | "open" | "failed";

export function txIndicator(view: TxView): TxIndicator {
  if (view.state.failed) return "failed";
  return view.state.open ? "open" : "none";
}

/** Commit needs a transaction that can still commit; Rollback also ends a failed one. Neither while a statement runs. */
export const canCommit = (view: TxView): boolean => view.state.open && !view.state.failed && !view.state.running;
export const canRollback = (view: TxView): boolean => (view.state.open || view.state.failed) && !view.state.running;

/** A file holds work that closing it would lose: a transaction that is open or failed (a failed one still holds locks until it ends). */
export const holdsTransaction = (view: TxView): boolean => view.state.open || view.state.failed;
