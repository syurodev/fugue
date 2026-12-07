import { describe, expect, it } from "vitest";
import { item } from "./fixtures";
import { activityLabel, placeLiveTurn, thinkingTokensLabel } from "./liveTurn";
import { buildRows } from "./turnModel";

const user = item({ id: "u", kind: "user_message", sequence: 1 });
const tool = item({ id: "tc", kind: "tool_call", sequence: 2, meta: { tool: "Read", status: "running" } });
const reasoning = item({ id: "r", kind: "reasoning", sequence: 3, view: { text: "Check the guard first." } });

describe("live turn labels", () => {
  it("words each activity", () => {
    expect(activityLabel("queued")).toBe("Queued…");
    expect(activityLabel("requesting")).toBe("Requesting…");
    expect(activityLabel("compacting")).toBe("Compacting…");
    expect(activityLabel("")).toBe("");
  });

  it("counts thinking tokens with a thousands separator and a singular", () => {
    expect(thinkingTokensLabel(1234)).toBe("1,234 thinking tokens");
    expect(thinkingTokensLabel(1)).toBe("1 thinking token");
    expect(thinkingTokensLabel(0)).toBe("");
    expect(thinkingTokensLabel(Number.NaN)).toBe("");
  });
});

describe("where the live turn shows", () => {
  it("shows Queued… on its own line before the turn has produced anything", () => {
    const placed = placeLiveTurn(buildRows([user]), true, "queued", 0);
    expect(placed).toEqual({ statusLine: { label: "Queued…", tokens: "" }, tokensRowKey: null });
  });

  it("shows Requesting… with the tokens when the last row cannot carry them", () => {
    const placed = placeLiveTurn(buildRows([user]), true, "requesting", 256);
    expect(placed.statusLine).toEqual({ label: "Requesting…", tokens: "256 thinking tokens" });
    expect(placed.tokensRowKey).toBeNull();
  });

  it("puts the tokens beside the last work group or reasoning row", () => {
    const rows = buildRows([user, tool]);
    expect(placeLiveTurn(rows, true, "", 40)).toEqual({ statusLine: null, tokensRowKey: rows[1]?.key });
    const withReasoning = buildRows([user, reasoning]);
    expect(placeLiveTurn(withReasoning, true, "requesting", 40)).toEqual({
      statusLine: { label: "Requesting…", tokens: "" },
      tokensRowKey: "r",
    });
  });

  it("shows nothing when the turn is over or there is nothing live", () => {
    const rows = buildRows([user, tool]);
    expect(placeLiveTurn(rows, false, "requesting", 99)).toEqual({ statusLine: null, tokensRowKey: null });
    expect(placeLiveTurn(rows, true, "", 0)).toEqual({ statusLine: null, tokensRowKey: null });
  });

  it("names tokens that arrive with no activity and no row to carry them", () => {
    expect(placeLiveTurn(buildRows([user]), true, "", 5).statusLine).toEqual({ label: "Thinking…", tokens: "5 thinking tokens" });
  });
});
