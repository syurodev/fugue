// How a context compaction reads as a quiet row (vendor-runtime §5.1.1, notice code `compacted`). The host writes
// the text as a fixed Fugue headline ("Context compacted (27459 tokens before)") and, when the CLI sent its summary,
// a blank line and the summary. The summary is untrusted vendor text: this model only splits it off, and the row
// shows it as plain text. Pure, so the table is testable without a DOM.

import type { TranscriptItemVM } from "../../../data";
import { displayView } from "../../../data";

export interface CompactedSummary {
  /** "Context compacted (27459 tokens before)": the host's headline. */
  readonly title: string;
  /** The CLI's own summary of the earlier conversation (plain, untrusted); empty until it arrives. */
  readonly body: string;
}

export function isCompactedNotice(item: TranscriptItemVM): boolean {
  return item.kind === "notice" && item.metadata.code === "compacted";
}

/** Splits the headline off the summary at the first blank line; no blank line means no summary yet. */
export function summarizeCompacted(item: TranscriptItemVM): CompactedSummary {
  const text = displayView(item).text;
  const at = text.indexOf("\n\n");
  const title = (at < 0 ? text : text.slice(0, at)).trim() || "Context compacted";
  return { title, body: at < 0 ? "" : text.slice(at + 2).trim() };
}
