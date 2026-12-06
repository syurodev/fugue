import { describe, expect, it } from "vitest";
import { item } from "./fixtures";
import { compactCount, turnFooters, turnMetaLabel } from "./turnMetaModel";
import { buildRows } from "./turnModel";

describe("compactCount", () => {
  it("shortens counts and returns nothing for none", () => {
    expect(compactCount(0)).toBe("");
    expect(compactCount(850)).toBe("850");
    expect(compactCount(1234)).toBe("1.2k");
    expect(compactCount(2000)).toBe("2k");
    expect(compactCount(12_400)).toBe("12k");
    expect(compactCount(1_540_000)).toBe("1.5M");
  });
});

describe("turnMetaLabel", () => {
  it("joins model, duration and tokens", () => {
    expect(turnMetaLabel({ model: "claude-opus", durationMillis: 12_000, tokens: 1234 })).toBe("claude-opus · 12s · 1.2k tokens");
  });

  it("omits whatever is missing", () => {
    expect(turnMetaLabel({ model: "", durationMillis: 4000, tokens: 0 })).toBe("4s");
    expect(turnMetaLabel({ model: "gpt", durationMillis: 0, tokens: 0 })).toBe("gpt");
    expect(turnMetaLabel({ model: " ", durationMillis: 0, tokens: 0 })).toBe("");
  });
});

describe("turnFooters", () => {
  const user = item({ id: "u1", kind: "user_message", sequence: 1, createdAt: "2026-12-06T10:00:00Z", updatedAt: "2026-12-06T10:00:00Z" });
  const a1 = item({
    id: "a1",
    kind: "assistant_message",
    sequence: 2,
    meta: { model: "m1" },
    createdAt: "2026-12-06T10:00:01Z",
    updatedAt: "2026-12-06T10:00:09Z",
  });
  const a2 = item({
    id: "a2",
    kind: "assistant_message",
    sequence: 3,
    meta: { model: "m1" },
    createdAt: "2026-12-06T10:00:10Z",
    updatedAt: "2026-12-06T10:00:12Z",
  });
  const usage = item({
    id: "us",
    kind: "usage",
    sequence: 4,
    meta: { inputTokens: 1000, outputTokens: 234 },
    createdAt: "2026-12-06T10:00:12Z",
    updatedAt: "2026-12-06T10:00:12Z",
  });

  it("puts the footer on the last assistant message of a finished turn", () => {
    const footers = turnFooters([user, a1, a2, usage], false);
    expect([...footers.keys()]).toEqual(["a2"]);
    expect(footers.get("a2")).toBe("m1 · 12s · 1.2k tokens");
  });

  it("gives the newest turn none while the session runs, but older turns keep theirs", () => {
    const u2 = item({ id: "u2", kind: "user_message", sequence: 5, turnId: "t2" });
    const b1 = item({ id: "b1", kind: "assistant_message", sequence: 6, turnId: "t2", meta: { model: "m2" } });
    const footers = turnFooters([user, a1, u2, b1], true);
    expect(footers.has("a1")).toBe(true);
    expect(footers.has("b1")).toBe(false);
  });

  it("skips a turn with a streaming item and one with nothing to say", () => {
    const streaming = { ...a1, streaming: a1.view };
    expect(turnFooters([user, streaming], false).size).toBe(0);
    const bare = item({ id: "x", kind: "assistant_message", sequence: 2 });
    expect(turnFooters([user, bare], false).size).toBe(0);
  });

  it("falls back to a model reported by another item of the turn", () => {
    const bare = item({ id: "x", kind: "assistant_message", sequence: 2 });
    const reasoning = item({ id: "r", kind: "reasoning", sequence: 3, meta: { model: "m3" } });
    expect(turnFooters([user, bare, reasoning], false).get("x")).toBe("m3");
  });
});

describe("buildRows footers", () => {
  it("attaches a footer to its assistant row only", () => {
    const a = item({ id: "a", kind: "assistant_message", sequence: 1 });
    const b = item({ id: "b", kind: "assistant_message", sequence: 2 });
    const rows = buildRows([a, b], new Map([["b", "m · 3s"]]));
    expect(rows.map((r) => ("footer" in r ? r.footer : undefined))).toEqual([undefined, "m · 3s"]);
  });
});
