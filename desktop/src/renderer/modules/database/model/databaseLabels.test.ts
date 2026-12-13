import { describe, expect, it } from "vitest";
import { dotClass, envBadge, envLabelError, envTone, isProdLike, normalizeEnvLabel } from "./databaseLabels";

describe("environment labels (FUG-291)", () => {
  it("gives each preset its own colour and a custom label a hue", () => {
    expect(envBadge("dev")).toEqual({ variant: "status", status: "success" });
    expect(envBadge("uat")).toEqual({ variant: "status", status: "info" });
    expect(envBadge("stg")).toEqual({ variant: "status", status: "warning" });
    expect(envBadge("prod")).toEqual({ variant: "status", status: "danger" });
    expect(envBadge("perf-lab")).toEqual({ variant: "hue", hue: "violet" });
  });

  it("ignores case and spaces when it classifies a label", () => {
    expect(normalizeEnvLabel("  PROD ")).toBe("prod");
    expect(envTone("Prod")).toBe("prod");
    expect(envTone("production")).toBe("custom");
  });

  it("is prod-like for prod and any custom label, never for dev, uat or stg", () => {
    expect(["dev", "uat", "stg"].some(isProdLike)).toBe(false);
    expect(isProdLike("prod")).toBe(true);
    expect(isProdLike("sandbox")).toBe(true);
  });

  it("requires a label", () => {
    expect(envLabelError("")).toBeDefined();
    expect(envLabelError("dev")).toBeUndefined();
  });

  it("paints a dot from a palette class only for one of the choices, and never from the stored text", () => {
    expect(dotClass("#3B82F6")).toBe("bg-blue-500");
    for (const bad of ["", "red", "#fff", "#12345g", "url(x)", "#123456"]) expect(dotClass(bad)).toBeUndefined();
  });
});
