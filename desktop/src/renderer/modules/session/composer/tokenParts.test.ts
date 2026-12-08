import { describe, expect, it } from "vitest";
import { formatTokenCount, tokenParts } from "./ContextUsagePill";

describe("tokenParts", () => {
  it("splits what formatTokenCount prints into digits and unit", () => {
    for (const tokens of [0, -5, Number.NaN, 850, 999, 1_000, 84_000, 1_250_000, 12_300, 2_000_000]) {
      const { value, suffix } = tokenParts(tokens);
      expect(`${value}${suffix}`).toBe(formatTokenCount(tokens));
    }
  });
});
