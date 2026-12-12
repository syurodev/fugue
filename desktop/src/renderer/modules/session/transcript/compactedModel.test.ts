import { describe, expect, it } from "vitest";
import { compactedTitle, compactingElapsed, compactionPhase, isCompactedNotice, summarizeCompacted } from "./compactedModel";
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

  it("tells running, done and failed compactions apart", () => {
    expect(compactionPhase(notice("status", "compacting"))).toBe("running");
    expect(compactionPhase(notice("status", "waiting"))).toBeUndefined();
    expect(compactionPhase(notice("compacted", "Context compacted"))).toBe("done");
    expect(compactionPhase(notice("compact_failed", "Compaction did not finish"))).toBe("failed");
    expect(compactionPhase(item({ id: "t", kind: "tool_call", sequence: 1, meta: { code: "status" }, view: { text: "compacting" } }))).toBeUndefined();
  });

  it("words the token count like the rest of the app and keeps old and bare headlines", () => {
    expect(compactedTitle("Context compacted (467266 tokens before)")).toBe("Context compacted (467.3k tokens before)");
    expect(compactedTitle("Context compacted (950 tokens before)")).toBe("Context compacted (950 tokens before)");
    expect(compactedTitle("Context compacted")).toBe("Context compacted");
    expect(summarizeCompacted(notice("compacted", "Context compacted (467266 tokens before)\n\nbody")).title).toBe("Context compacted (467.3k tokens before)");
  });

  it("measures the running time from the first status frame, growing with the clock", () => {
    const running = item({
      id: "n",
      kind: "notice",
      sequence: 1,
      meta: { code: "status" },
      view: { text: "compacting" },
      createdAt: "2026-12-01T10:00:00Z",
      updatedAt: "2026-12-01T10:00:30Z",
    });
    expect(compactingElapsed(running, Date.parse("2026-12-01T10:01:05Z"))).toBe("1m 5s");
    // A clock behind the last revision (a reload) never shows less than the host's own span.
    expect(compactingElapsed(running, Date.parse("2026-12-01T10:00:00Z"))).toBe("30s");
    expect(compactingElapsed(item({ id: "n", kind: "notice", sequence: 1 }), Date.now())).toBe("");
  });
});
