// How a context compaction reads as a quiet row (vendor-runtime §5.1.1, notice code `compacted`). The host writes
// the text as a fixed Fugue headline ("Context compacted (27459 tokens before)") and, when the CLI sent its summary,
// a blank line and the summary. The summary is untrusted vendor text: this model only splits it off, and the row
// shows it as plain text. Pure, so the table is testable without a DOM.

import type { TranscriptItemVM } from "../../../data";
import { displayView } from "../../../data";
import { formatTokenCount } from "../composer/ContextUsagePill";
import { formatDuration } from "./rowSpec";

export interface CompactedSummary {
  /** "Context compacted (27.5k tokens before)": the host's headline. */
  readonly title: string;
  /** The CLI's own summary of the earlier conversation (plain, untrusted); empty until it arrives. */
  readonly body: string;
}

export function isCompactedNotice(item: TranscriptItemVM): boolean {
  return item.kind === "notice" && item.metadata.code === "compacted";
}

/**
 * One compaction is one row (FUG-242): the host keeps a single notice and revises it. While the CLI compacts it is a
 * `status` notice reading "compacting" (running); `compact_boundary` turns it into `compacted` (done); a stream that
 * ends first turns it into `compact_failed`.
 */
export type CompactionPhase = "running" | "done" | "failed";

export function compactionPhase(item: TranscriptItemVM): CompactionPhase | undefined {
  if (item.kind !== "notice") return undefined;
  const code = item.metadata.code;
  if (code === "compacted") return "done";
  if (code === "compact_failed") return "failed";
  if (code === "status" && displayView(item).text.trim() === "compacting") return "running";
  return undefined;
}

const PRE_TOKENS_RE = /\((\d+) tokens before\)/;

/** The host writes the raw count ("(467266 tokens before)"); the row words it like the rest of the app ("467.3k tokens before"). */
export function compactedTitle(headline: string): string {
  return headline.replace(PRE_TOKENS_RE, (_, count: string) => `(${formatTokenCount(Number(count))} tokens before)`);
}

/** Time a compaction has been running, from its first status frame to `nowMs`; empty when the host gave no start. */
export function compactingElapsed(item: TranscriptItemVM, nowMs: number): string {
  const start = Date.parse(item.createdAt);
  const end = Math.max(nowMs, Date.parse(item.updatedAt) || 0);
  return Number.isFinite(start) && end > start ? formatDuration(Math.floor((end - start) / 1000) * 1000) : "";
}

/** Splits the headline off the summary at the first blank line; no blank line means no summary yet. */
export function summarizeCompacted(item: TranscriptItemVM): CompactedSummary {
  const text = displayView(item).text;
  const at = text.indexOf("\n\n");
  const title = compactedTitle((at < 0 ? text : text.slice(0, at)).trim() || "Context compacted");
  return { title, body: at < 0 ? "" : text.slice(at + 2).trim() };
}
