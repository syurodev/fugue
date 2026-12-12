// How a vendor process that ended by itself reads in the transcript (vendor-runtime §11, notice code `vendor_exit`).
// The host writes the exit code as a typed field and the text as a fixed Fugue sentence followed, when the process
// left any stderr, by a blank line and the redacted stderr tail. The tail is untrusted vendor text: this model only
// splits it off, and the row shows it as plain text. Pure, so the table is testable without a DOM.

import { displayView, type TranscriptItemVM, VENDOR_LABELS } from "../../../data";

export interface VendorExitSummary {
  /** "Claude exited (code 1)", or "Claude exited" when the code is not known. */
  readonly title: string;
  /** The stderr tail (plain, untrusted); empty when there is none or the content is locked. */
  readonly tail: string;
  /** The vault was locked: the code and the tail are hidden. */
  readonly locked: boolean;
}

export function isVendorExitNotice(item: TranscriptItemVM): boolean {
  return item.kind === "notice" && item.metadata.code === "vendor_exit";
}

/** The vendor's display name, from the session it belongs to and never from the text. */
export function vendorName(vendor: string): string {
  return (VENDOR_LABELS as Readonly<Record<string, string>>)[vendor] ?? "The vendor";
}

// The fixed sentence an older row carries without the typed code; matched only at the start of the text.
const LEGACY_CODE_RE = /^The vendor process exited by itself with exit code (-?\d+)\./;

/** Splits the Fugue sentence off the stderr tail at the first blank line; no blank line means no tail. */
export function splitExitText(text: string): { readonly lead: string; readonly tail: string } {
  const at = text.indexOf("\n\n");
  if (at < 0) return { lead: text, tail: "" };
  return { lead: text.slice(0, at), tail: text.slice(at + 2).trim() };
}

function exitCodeOf(item: TranscriptItemVM): number | undefined {
  const view = displayView(item);
  const legacy = LEGACY_CODE_RE.exec(splitExitText(view.text).lead);
  return view.exitCode ?? (legacy ? Number(legacy[1]) : undefined);
}

/** The code of the newest `vendor_exit` notice among the items (oldest first); undefined when there is none or its content is locked. */
export function lastVendorExitCode(items: readonly TranscriptItemVM[]): number | undefined {
  for (let i = items.length - 1; i >= 0; i--) {
    const item = items[i];
    if (item && isVendorExitNotice(item)) return item.contentLocked ? undefined : exitCodeOf(item);
  }
  return undefined;
}

export function summarizeVendorExit(item: TranscriptItemVM, vendor: string): VendorExitSummary {
  const locked = item.contentLocked;
  const name = vendorName(vendor);
  if (locked) return { title: `${name} exited`, tail: "", locked };
  const { tail } = splitExitText(displayView(item).text);
  const code = exitCodeOf(item);
  return { title: code === undefined ? `${name} exited` : `${name} exited (code ${code})`, tail, locked };
}
