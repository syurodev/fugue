// The hover actions of a message (FUG-201): the clock time shown beside the copy button and the full
// date in its tooltip. Pure: locale and zone arrive as arguments so the output is deterministic.

import { formatTimestamp } from "../../../../data";

export interface MessageTime {
  /** "14:32": short enough to sit beside the buttons. */
  readonly label: string;
  /** "Dec 6, 2026, 2:32 PM": the tooltip. */
  readonly full: string;
}

export function messageTime(createdAt: string, locale?: string, timeZone?: string): MessageTime | null {
  const ms = Date.parse(createdAt);
  // formatTimestamp hands a value it cannot read back unchanged; that means there is no time to show.
  const full = formatTimestamp(createdAt, { locale, timeZone });
  if (Number.isNaN(ms) || full === createdAt) return null;
  try {
    return { label: new Intl.DateTimeFormat(locale, { timeStyle: "short", timeZone }).format(new Date(ms)), full };
  } catch {
    return null;
  }
}
