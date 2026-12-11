import { describe, expect, it } from "vitest";
import { inReference, LINE_WINDOW, lineWindow, moveWindow, scrollTarget } from "./fileViewModel";

describe("lineWindow", () => {
  it("draws a small file whole", () => {
    expect(lineWindow(120, 50)).toEqual({ start: 0, end: 120 });
  });

  it("opens a large file at the top, or around the referenced line", () => {
    expect(lineWindow(10_000, undefined)).toEqual({ start: 0, end: LINE_WINDOW });
    const around = lineWindow(10_000, 5000);
    expect(around.end - around.start).toBe(LINE_WINDOW);
    expect(around.start).toBeLessThan(4999);
    expect(around.end).toBeGreaterThan(5000);
  });

  it("keeps the window inside the file at both ends", () => {
    expect(lineWindow(10_000, 3).start).toBe(0);
    expect(lineWindow(10_000, 9_999)).toEqual({ start: 10_000 - LINE_WINDOW, end: 10_000 });
    expect(lineWindow(10_000, 99_999).end).toBe(10_000);
  });
});

describe("moveWindow", () => {
  it("steps up and down and stays inside the file", () => {
    const w = { start: 2000, end: 4000 };
    expect(moveWindow(w, 10_000, "earlier")).toEqual({ start: 0, end: 2000 });
    expect(moveWindow(w, 10_000, "later")).toEqual({ start: 4000, end: 6000 });
    expect(moveWindow({ start: 8000, end: 10_000 }, 10_000, "later")).toEqual({ start: 8000, end: 10_000 });
    expect(moveWindow({ start: 0, end: 2000 }, 10_000, "earlier")).toEqual({ start: 0, end: 2000 });
  });
});

describe("scrollTarget and inReference", () => {
  it("clamps the line into the file and ignores a missing one", () => {
    expect(scrollTarget(40, 100)).toBe(40);
    expect(scrollTarget(400, 100)).toBe(100);
    expect(scrollTarget(undefined, 100)).toBeUndefined();
    expect(scrollTarget(0, 100)).toBeUndefined();
    expect(scrollTarget(5, 0)).toBeUndefined();
  });

  it("marks the referenced line or range", () => {
    expect(inReference(5, 5, undefined)).toBe(true);
    expect(inReference(6, 5, undefined)).toBe(false);
    expect(inReference(7, 5, 9)).toBe(true);
    expect(inReference(10, 5, 9)).toBe(false);
    expect(inReference(1, undefined, undefined)).toBe(false);
  });
});
