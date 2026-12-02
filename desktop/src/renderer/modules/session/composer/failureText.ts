import type { DraftSendError } from "../../../data";

const KNOWN: Readonly<Record<string, string>> = {
  "vendor.capacity": "The vendor has no free capacity right now. Try again in a moment.",
  "vendor.vault_locked": "The vault is locked. Unlock it, then send again.",
  "vendor.not_installed": "The vendor's CLI is not installed.",
  "vendor.logged_out": "The vendor is signed out. Sign in, then send again.",
  "host.unavailable": "The host is not reachable.",
};

/** The reason shown above the composer. The host's code picks the wording; its own message is the fallback. */
export function failureText(error: DraftSendError): string {
  return KNOWN[error.code] ?? (error.message || "The host refused the request.");
}
