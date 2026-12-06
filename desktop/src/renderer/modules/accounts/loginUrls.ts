// Strict external URL boundary for untrusted CLI login output (DA-E18, ES-04).
// Extraction and opening live in the data layer (`safeUrls`); this module adds
// the URL extraction from CLI prompt text.

import { BLOCKED_HTTPS_URL_ERROR, isSafeHttpsUrl, openSafeHttpsUrl } from "../../data";

export { BLOCKED_HTTPS_URL_ERROR, isSafeHttpsUrl, openSafeHttpsUrl };

export interface LoginUrlItem {
  readonly url: string;
  readonly hostname: string;
}

/**
 * Extracts deduplicated, public `https://` URLs and their destination hostnames
 * from untrusted CLI prompt text, preserving order. Non-https, loopback, private,
 * and malformed tokens are ignored.
 */
export function extractLoginUrls(prompt: string): LoginUrlItem[] {
  if (!prompt) return [];
  const out: LoginUrlItem[] = [];
  const seen = new Set<string>();
  const tokens = prompt.split(/[\s"'<>()[\]{}]+/);
  for (const token of tokens) {
    const candidate = token.replace(/[.,;:!?]+$/, "");
    if (!isSafeHttpsUrl(candidate) || seen.has(candidate)) continue;
    seen.add(candidate);
    out.push({ url: candidate, hostname: new URL(candidate).hostname });
  }
  return out;
}

/** Convenience list of safe `https://` URLs extracted from CLI output. */
export function extractHttpsUrls(prompt: string): string[] {
  return extractLoginUrls(prompt).map((item) => item.url);
}
