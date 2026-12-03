import type { DraftSendError } from "../../../data";

const KNOWN: Readonly<Record<string, string>> = {
  "vendor.capacity": "The vendor has no free capacity right now. Close an active session or try again in a moment.",
  "vendor.vault_locked": "The vault is locked. Unlock it, then send again.",
  "vault.locked": "The vault is locked. Unlock it, then send again.",
  "vendor.not_installed": "The vendor's CLI is not installed. Install it and refresh to start sessions.",
  "vendor.logged_out": "The vendor is signed out. Sign in from Accounts, then send again.",
  "vendor.needs_login": "The vendor is signed out. Sign in from Accounts, then send again.",
  "account.paused": "This account is paused until its vendor quota resets. Wait for reset or switch accounts.",
  "vendor.session_state": "This session cannot continue. Start a new session.",
  "session.detached": "This session is detached after a host restart. Resume or close it.",
  "budget.exceeded": "This run reached its budget limit. Extend the budget or end the run.",
  rate_limited: "Rate limit reached. Wait a moment, then send again.",
  "host.unavailable": "The host is not reachable.",
  "draft.busy": "A send is already in progress.",
};

/**
 * The reason shown above the composer. Maps strictly from the host's public
 * error code; never leaks raw host/transport `rawMessage` to the DOM.
 */
export function failureText(error: DraftSendError): string {
  return KNOWN[error.code] ?? "The host refused the request. Check the connection and try again.";
}
