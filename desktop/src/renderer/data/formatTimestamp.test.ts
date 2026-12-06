import { describe, expect, it } from "vitest";
import { formatCountdown, formatTimestamp } from "./formatTimestamp";

const UTC = { locale: "en-US", timeZone: "UTC" } as const;
const ISO = "2026-12-03T04:00:00Z";
const ms = Date.parse(ISO);

describe("formatTimestamp", () => {
  it("renders a valid ISO-8601 UTC instant as a localized date and time", () => {
    expect(formatTimestamp(ISO, UTC)).toBe("Dec 3, 2026, 4:00 AM");
  });

  it("honors the time zone", () => {
    expect(formatTimestamp(ISO, { locale: "en-US", timeZone: "Asia/Tokyo" })).toBe("Dec 3, 2026, 1:00 PM");
  });

  it("appends a countdown when a clock is given", () => {
    expect(formatTimestamp(ISO, { ...UTC, nowMs: ms - (2 * 24 + 3) * 3_600_000 })).toBe("Dec 3, 2026, 4:00 AM (in 2d 3h)");
  });

  it("falls back to the original string for non-ISO or invalid values", () => {
    for (const value of ["", "tomorrow", "2026-12-03", "2026-12-03 04:00:00", "2026-12-03T04:00:00", "2026-13-45T99:00:00Z"]) {
      expect(formatTimestamp(value, UTC)).toBe(value);
    }
  });
});

describe("formatCountdown", () => {
  it("uses at most two units", () => {
    expect(formatCountdown(45 * 60_000)).toBe("in 45m");
    expect(formatCountdown(90 * 60_000)).toBe("in 1h 30m");
    expect(formatCountdown(26 * 3_600_000)).toBe("in 1d 2h");
    expect(formatCountdown(24 * 3_600_000)).toBe("in 1d");
  });

  it("handles sub-minute and past instants", () => {
    expect(formatCountdown(10_000)).toBe("in under a minute");
    expect(formatCountdown(-10_000)).toBe("just now");
    expect(formatCountdown(-3 * 3_600_000)).toBe("3h ago");
  });
});
