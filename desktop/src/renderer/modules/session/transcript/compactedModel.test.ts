import { describe, expect, it } from "vitest";
import { isCompactedNotice, summarizeCompacted } from "./compactedModel";
import { item } from "./fixtures";
import { activityLabel } from "./liveTurn";

const notice = (code: string, text: string) => item({ id: "n1", kind: "notice", sequence: 1, meta: { code, level: "info", status: "" }, view: { text } });

describe("compacted notices", () => {
  it("recognizes only a notice with the compacted code", () => {
    expect(isCompactedNotice(notice("compacted", "Context compacted"))).toBe(true);
    expect(isCompactedNotice(notice("status", "Context compacted"))).toBe(false);
    expect(isCompactedNotice(item({ id: "t", kind: "tool_call", sequence: 1, meta: { code: "compacted" } }))).toBe(false);
  });

  it("splits the headline from the summary at the first blank line", () => {
    expect(summarizeCompacted(notice("compacted", "Context compacted (10 tokens before)\n\nSummary:\n\nline two"))).toEqual({
      title: "Context compacted (10 tokens before)",
      body: "Summary:\n\nline two",
    });
  });

  it("has no body until the summary arrives", () => {
    expect(summarizeCompacted(notice("compacted", "Context compacted"))).toEqual({ title: "Context compacted", body: "" });
    expect(summarizeCompacted(notice("compacted", "")).title).toBe("Context compacted");
  });

  it("reads the checking_permission activity as a status line", () => {
    expect(activityLabel("checking_permission")).toBe("Checking permission…");
  });
});
