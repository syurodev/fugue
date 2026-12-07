// Human-readable form of a host-reported ISO-8601 instant (FUG-200). Pure: the clock, locale and
// time zone arrive as arguments so the output is deterministic under test.

export interface TimestampFormat {
  /** When set, a relative countdown ("in 2d 3h") is appended; omitted, only the absolute time shows. */
  readonly nowMs?: number;
  readonly locale?: string;
  readonly timeZone?: string;
}

// RFC 3339 / ISO-8601 instant with an explicit zone; a zoneless string is ambiguous and is not guessed.
const ISO_INSTANT = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(?::\d{2}(?:\.\d+)?)?(?:Z|[+-]\d{2}:\d{2})$/;

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

/** "in 2d 3h", "in 45m", "in under a minute", "3h ago"; two units at most. */
export function formatCountdown(deltaMs: number): string {
  const abs = Math.abs(deltaMs);
  if (abs < MINUTE) return deltaMs >= 0 ? "in under a minute" : "just now";
  const days = Math.floor(abs / DAY);
  const hours = Math.floor((abs % DAY) / HOUR);
  const minutes = Math.floor((abs % HOUR) / MINUTE);
  const parts = days > 0 ? [`${days}d`, hours > 0 ? `${hours}h` : ""] : hours > 0 ? [`${hours}h`, minutes > 0 ? `${minutes}m` : ""] : [`${minutes}m`];
  const span = parts.filter(Boolean).join(" ");
  return deltaMs >= 0 ? `in ${span}` : `${span} ago`;
}

/** The age of something in one unit, for a tight line: "now", "5m", "2h", "3d". A future instant reads "now". */
export function formatAge(ageMs: number): string {
  if (ageMs < MINUTE) return "now";
  if (ageMs < HOUR) return `${Math.floor(ageMs / MINUTE)}m`;
  if (ageMs < DAY) return `${Math.floor(ageMs / HOUR)}h`;
  return `${Math.floor(ageMs / DAY)}d`;
}

/** Localized date and time for an ISO-8601 instant; any other value is returned unchanged. */
export function formatTimestamp(value: string, options: TimestampFormat = {}): string {
  if (!ISO_INSTANT.test(value)) return value;
  const ms = Date.parse(value);
  if (Number.isNaN(ms)) return value;
  let absolute: string;
  try {
    absolute = new Intl.DateTimeFormat(options.locale, { dateStyle: "medium", timeStyle: "short", timeZone: options.timeZone }).format(new Date(ms));
  } catch {
    return value;
  }
  return options.nowMs === undefined ? absolute : `${absolute} (${formatCountdown(ms - options.nowMs)})`;
}
