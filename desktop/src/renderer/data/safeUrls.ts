// Strict external URL boundary for links the app opens on explicit user click
// (DA-E18, ES-04). Only public `https:` destinations may be opened; loopback,
// private-network, link-local, non-https schemes, embedded credentials,
// backslashes, and control/bidi characters are all blocked. Modules share this
// through the data layer's index; the accounts login flow adds extraction.

import { isPublicImageUrl } from "../../shared/remoteImage";

export const BLOCKED_HTTPS_URL_ERROR = "Only valid public https URLs may be opened.";

// Rejects control characters, whitespace, and Unicode bidi override/isolate code points.
function hasUnsafeUrlChar(raw: string): boolean {
  for (let i = 0; i < raw.length; i++) {
    const code = raw.charCodeAt(i);
    if (code <= 0x20 || (code >= 0x7f && code <= 0x9f)) return true;
    if ((code >= 0x202a && code <= 0x202e) || (code >= 0x2066 && code <= 0x2069)) return true;
  }
  return false;
}

/**
 * Validates that `raw` is a safe, public `https:` URL with no userinfo (`@`),
 * no backslashes, no control/whitespace/bidi characters, and a non-private,
 * non-loopback hostname (reusing the SSRF host filter from `shared/remoteImage`).
 * Query parameters such as `redirect_uri=http://localhost:...` remain valid
 * when the outer destination hostname is public (e.g. `claude.ai`).
 */
export function isSafeHttpsUrl(raw: string): boolean {
  if (!raw || hasUnsafeUrlChar(raw)) return false;
  if (!/^https:\/\//i.test(raw)) return false;
  const afterScheme = raw.slice("https://".length);
  const authorityEnd = afterScheme.search(/[/?#]/);
  const authority = authorityEnd >= 0 ? afterScheme.slice(0, authorityEnd) : afterScheme;
  if (!authority || authority.includes("@") || authority.includes("\\")) return false;
  return isPublicImageUrl(raw);
}

/**
 * Opens a public `https:` URL via the hardened Electron window-open handler
 * (`window.open` -> `hardenContents` -> `shell.openExternal`). Never opens
 * non-https or private/loopback URLs, and never auto-opens without a click.
 */
export function openSafeHttpsUrl(
  raw: string,
  opener: (url: string) => void = (url) => {
    window.open(url, "_blank", "noopener,noreferrer");
  },
): { readonly ok: true } | { readonly ok: false; readonly error: string } {
  if (!isSafeHttpsUrl(raw)) {
    return { ok: false, error: BLOCKED_HTTPS_URL_ERROR };
  }
  try {
    const normalized = new URL(raw).href;
    if (!isSafeHttpsUrl(normalized)) {
      return { ok: false, error: BLOCKED_HTTPS_URL_ERROR };
    }
    opener(normalized);
    return { ok: true };
  } catch {
    return { ok: false, error: BLOCKED_HTTPS_URL_ERROR };
  }
}
