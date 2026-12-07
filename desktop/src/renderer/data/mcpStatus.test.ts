import { describe, expect, it } from "vitest";
import { describeMcpSummary, groupMcpServers, MCP_STATE_META, mcpStateOf, summarizeMcp } from "./mcpStatus";

describe("mcpStateOf", () => {
  it.each([
    ["connected", "connected"],
    ["Connected", "connected"],
    ["needs-auth", "needs-auth"],
    ["needs_auth", "needs-auth"],
    ["NEEDS_AUTH", "needs-auth"],
    ["failed", "failed"],
    ["error", "failed"],
    ["disabled", "disabled"],
    ["pending", "connecting"],
    ["Pending", "connecting"],
    ["something-new", "unknown"],
    ["", "unknown"],
  ] as const)("maps %j to %s", (status, state) => {
    expect(mcpStateOf(status)).toBe(state);
  });

  it("gives every state a distinct glyph shape, a sentence-case label and a section", () => {
    const metas = Object.values(MCP_STATE_META);
    expect(new Set(metas.map((m) => m.glyph)).size).toBe(metas.length);
    for (const m of metas) expect(m.label).toMatch(/^[A-Z][a-z]/);
    expect(MCP_STATE_META["needs-auth"].section).toBe("attention");
    expect(MCP_STATE_META.failed.section).toBe("attention");
    expect(MCP_STATE_META.connecting.section).toBe("connected");
    expect(MCP_STATE_META.unknown.section).toBe("attention");
    expect(MCP_STATE_META.disabled.section).toBe("disabled");
  });
});

const SERVERS = [
  { name: "zeta", status: "connected" },
  { name: "idea", status: "error" },
  { name: "off-two", status: "disabled" },
  { name: "plugin:atlassian", status: "needs_auth" },
  { name: "alpha", status: "connected" },
  { name: "mystery", status: "something-new" },
  { name: "warming-up", status: "pending" },
  { name: "off-one", status: "disabled" },
];

describe("groupMcpServers", () => {
  it("groups by section and sorts each: needs-auth before failed before unknown, then by name", () => {
    const g = groupMcpServers(SERVERS);
    expect(g.connected.map((s) => `${s.name}:${s.state}`)).toEqual(["alpha:connected", "zeta:connected", "warming-up:connecting"]);
    expect(g.attention.map((s) => `${s.name}:${s.state}`)).toEqual(["plugin:atlassian:needs-auth", "idea:failed", "mystery:unknown"]);
    expect(g.disabled.map((s) => s.name)).toEqual(["off-one", "off-two"]);
  });

  it("filters by name, case-insensitively, across every section", () => {
    const g = groupMcpServers(SERVERS, "  OFF");
    expect(g.connected).toEqual([]);
    expect(g.attention).toEqual([]);
    expect(g.disabled.map((s) => s.name)).toEqual(["off-one", "off-two"]);
  });
});

describe("summaries", () => {
  it("counts connected and attention servers over the whole list", () => {
    expect(summarizeMcp(SERVERS)).toEqual({ total: 8, connected: 2, connecting: 1, attention: 3 });
  });

  it("words the summary for the chip tooltip", () => {
    expect(describeMcpSummary({ total: 26, connected: 6, connecting: 0, attention: 2 })).toBe("6 of 26 connected, 2 need attention");
    expect(describeMcpSummary({ total: 26, connected: 6, connecting: 0, attention: 1 })).toBe("6 of 26 connected, 1 needs attention");
    expect(describeMcpSummary({ total: 3, connected: 3, connecting: 0, attention: 0 })).toBe("3 of 3 connected");
    expect(describeMcpSummary({ total: 26, connected: 24, connecting: 2, attention: 0 })).toBe("24 of 26 connected, 2 connecting");
  });
});
