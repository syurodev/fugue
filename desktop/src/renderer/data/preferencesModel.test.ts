import { describe, expect, it } from "vitest";
import {
  DEFAULT_PREFERENCES,
  decodePreferences,
  encodePreferences,
  normalizeUiScale,
  PreferencesDecodeError,
  resolveThemeMode,
  uiScaleLabel,
} from "./preferencesModel";

describe("app preferences document (FUG-148)", () => {
  it("reads an empty document as the defaults", () => {
    expect(decodePreferences("")).toEqual({ document: DEFAULT_PREFERENCES, higherSchema: false });
  });

  it("round-trips the envelope the Gio app writes", () => {
    const raw = JSON.stringify({ schema_version: 1, theme_mode: "dark", ui_scale: 1.25 });
    expect(decodePreferences(raw)).toEqual({ document: { themeMode: "dark", uiScale: 1.25 }, higherSchema: false });
    expect(JSON.parse(encodePreferences({ themeMode: "light", uiScale: 1.1 }))).toEqual({ schema_version: 1, theme_mode: "light", ui_scale: 1.1 });
  });

  it("normalizes an unknown theme to system and a scale to the nearest step", () => {
    expect(decodePreferences('{"schema_version":1,"theme_mode":"neon","ui_scale":1.2}').document).toEqual({ themeMode: "system", uiScale: 1.25 });
    expect(normalizeUiScale(0)).toBe(1);
    expect(normalizeUiScale(Number.NaN)).toBe(1);
    expect(normalizeUiScale(0.5)).toBe(0.9);
    expect(uiScaleLabel(1.1)).toBe("110%");
  });

  it("returns the defaults and flags a document from a newer schema, so it is never overwritten", () => {
    expect(decodePreferences('{"schema_version":2,"theme_mode":"dark"}')).toEqual({ document: DEFAULT_PREFERENCES, higherSchema: true });
  });

  it("refuses a document that is not an object", () => {
    expect(() => decodePreferences("not json")).toThrow(PreferencesDecodeError);
    expect(() => decodePreferences("[1]")).toThrow(PreferencesDecodeError);
  });

  it("resolves system by what the operating system prefers and reads light when it cannot tell", () => {
    expect(resolveThemeMode("system", true)).toBe("dark");
    expect(resolveThemeMode("system", false)).toBe("light");
    expect(resolveThemeMode("system", undefined)).toBe("light");
    expect(resolveThemeMode("dark", false)).toBe("dark");
    expect(resolveThemeMode("light", true)).toBe("light");
  });
});
