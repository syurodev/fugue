import { describe, expect, it } from "vitest";
import {
  clampSidebarWidth,
  clampSize,
  RESIZE_STEP_LARGE_PX,
  RESIZE_STEP_PX,
  resizeKeyTarget,
  SIDEBAR_WIDTH_DEFAULT,
  SIDEBAR_WIDTH_MAX,
  SIDEBAR_WIDTH_MIN,
} from "./resizeModel";

describe("sidebar width limits (FUG-320)", () => {
  it("keeps a width between 200 and 480 and rounds to whole pixels", () => {
    expect(clampSidebarWidth(100)).toBe(SIDEBAR_WIDTH_MIN);
    expect(clampSidebarWidth(9000)).toBe(SIDEBAR_WIDTH_MAX);
    expect(clampSidebarWidth(300.4)).toBe(300);
  });

  it("falls back to 260 for anything that is not a finite number", () => {
    for (const bad of [undefined, null, "300", Number.NaN, Number.POSITIVE_INFINITY]) expect(clampSidebarWidth(bad)).toBe(SIDEBAR_WIDTH_DEFAULT);
    expect(SIDEBAR_WIDTH_DEFAULT).toBe(260);
  });
});

describe("clampSize", () => {
  it("clamps into the range, and a turned-around range collapses to min", () => {
    expect(clampSize(5, 10, 20)).toBe(10);
    expect(clampSize(25, 10, 20)).toBe(20);
    expect(clampSize(15, 10, 20)).toBe(15);
    expect(clampSize(15, 10, 5)).toBe(10);
    expect(clampSize(Number.NaN, 10, 20)).toBe(10);
  });
});

describe("resizeKeyTarget", () => {
  const range = { value: 300, min: 200, max: 480 };

  it("moves by 16px, or 64px with Shift, in either arrow pair", () => {
    expect(resizeKeyTarget("ArrowRight", false, range)).toBe(300 + RESIZE_STEP_PX);
    expect(resizeKeyTarget("ArrowDown", false, range)).toBe(316);
    expect(resizeKeyTarget("ArrowLeft", false, range)).toBe(284);
    expect(resizeKeyTarget("ArrowUp", true, range)).toBe(300 - RESIZE_STEP_LARGE_PX);
    expect(resizeKeyTarget("ArrowRight", true, range)).toBe(364);
  });

  it("stops at the ends of the range", () => {
    expect(resizeKeyTarget("ArrowLeft", true, { ...range, value: 210 })).toBe(200);
    expect(resizeKeyTarget("ArrowRight", true, { ...range, value: 470 })).toBe(480);
  });

  it("jumps to min on Home and to max on End, and ignores other keys", () => {
    expect(resizeKeyTarget("Home", false, range)).toBe(200);
    expect(resizeKeyTarget("End", false, range)).toBe(480);
    expect(resizeKeyTarget("a", false, range)).toBeNull();
    expect(resizeKeyTarget("Enter", false, range)).toBeNull();
  });
});
