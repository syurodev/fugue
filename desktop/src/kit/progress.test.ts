import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { clampUnit, lineRowCount, Progress, progressSegments, resolveProgressTone } from "./Progress";

describe("Progress primitive (ui-kit §6.5)", () => {
  it("clamps fractions to [0, 1]", () => {
    expect(clampUnit(-0.5)).toBe(0);
    expect(clampUnit(Number.NaN)).toBe(0);
    expect(clampUnit(0.42)).toBe(0.42);
    expect(clampUnit(1.7)).toBe(1);
  });

  it("resolves level tones by threshold and allows raising, never lowering", () => {
    expect(resolveProgressTone("default", 0.42)).toBe("success");
    expect(resolveProgressTone("default", 0.699)).toBe("success");
    expect(resolveProgressTone("default", 0.7)).toBe("warning");
    expect(resolveProgressTone("default", 0.849)).toBe("warning");
    expect(resolveProgressTone("default", 0.85)).toBe("danger");
    expect(resolveProgressTone("default", 1)).toBe("danger");

    // Caller floor can raise tone, never lower it.
    expect(resolveProgressTone("warning", 0.2)).toBe("warning");
    expect(resolveProgressTone("danger", 0.1)).toBe("danger");
    expect(resolveProgressTone("success", 0.9)).toBe("danger");
    expect(resolveProgressTone("warning", 0.9)).toBe("danger");
    expect(resolveProgressTone("info", 0.95)).toBe("info");
  });

  it("computes line counts from width", () => {
    expect(lineRowCount(0)).toBe(0);
    expect(lineRowCount(3)).toBe(1);
    expect(lineRowCount(8)).toBe(2);
    expect(lineRowCount(100)).toBe(20);
  });

  it("splits segments across used, secondary (quota_gate), and rest", () => {
    // 20 segments: value=0.40 -> 8 used, secondary=0.70 -> 6 secondary (up to 14), 6 rest
    const segs = progressSegments(20, 0.4, 0.7);
    expect(segs.filter((s) => s === "used")).toHaveLength(8);
    expect(segs.filter((s) => s === "secondary")).toHaveLength(6);
    expect(segs.filter((s) => s === "rest")).toHaveLength(6);

    // Secondary disabled when <= value
    const pastGate = progressSegments(20, 0.88, 0.85);
    expect(pastGate.filter((s) => s === "secondary")).toHaveLength(0);

    // Non-zero tiny value lights at least the first bar
    const tiny = progressSegments(20, 0.01, 0);
    expect(tiny[0]).toBe("used");
  });

  it("renders accessible progressbar markup using semantic tokens only", () => {
    const html = renderToStaticMarkup(createElement(Progress, { value: 0.42, secondary: 0.85, segments: 20, label: "5h quota" }));
    expect(html).toContain('role="progressbar"');
    expect(html).toContain('aria-valuenow="42"');
    expect(html).toContain('data-tone="success"');
    expect(html).toContain('data-secondary="0.8500"');
    expect(html).toContain('data-segment="used"');
    expect(html).toContain('data-segment="secondary"');
    expect(html).toContain('data-segment="rest"');
  });
});
