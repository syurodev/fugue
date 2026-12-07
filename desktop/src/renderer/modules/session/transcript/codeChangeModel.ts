// How a published code change reads in the transcript (notice code `code_change_published`). The host writes the
// row text itself ("Opened pull request owner/repo #42") and the vendor's address as a separate, untrusted link.
// The model keeps the link only when it is a public https URL, so a javascript:, http: or private address gives a
// row with no link. Pure, so the table is testable without a DOM.

import { displayView, isSafeHttpsUrl, type TranscriptItemVM } from "../../../data";

export interface CodeChangeSummary {
  /** The plain row text; the vault being locked leaves a generic label. */
  readonly text: string;
  /** The address to open on click, or null when there is none or it is not a safe https URL. */
  readonly href: string | null;
}

export function isCodeChangeNotice(item: TranscriptItemVM): boolean {
  return item.kind === "notice" && item.metadata.code === "code_change_published";
}

export function summarizeCodeChange(item: TranscriptItemVM): CodeChangeSummary {
  if (item.contentLocked) return { text: "Code change published", href: null };
  const view = displayView(item);
  return { text: view.text || "Code change published", href: view.link && isSafeHttpsUrl(view.link) ? view.link : null };
}
