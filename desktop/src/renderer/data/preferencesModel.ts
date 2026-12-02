// The app preferences document of fugue.appstate.v1 (FUG-148). The host stores
// the bytes verbatim; this is the versioned JSON envelope the Gio app already
// writes (ui/internal/settings/prefs.go), so both clients read each other's
// document. A document from a newer schema is never overwritten.

export type ThemeModePref = "system" | "light" | "dark";

export const THEME_MODES: readonly ThemeModePref[] = ["system", "light", "dark"];
export const UI_SCALES: readonly number[] = [0.9, 1, 1.1, 1.25];

/** The version of the envelope this client writes. */
export const PREFS_SCHEMA_VERSION = 1;

export interface PreferencesDocument {
  readonly themeMode: ThemeModePref;
  readonly uiScale: number;
}

export const DEFAULT_PREFERENCES: PreferencesDocument = { themeMode: "system", uiScale: 1 };

export interface PreferencesVM extends PreferencesDocument {
  /** The CAS token the next save expects; 0 when nothing was ever stored. */
  readonly revision: bigint;
  /** The stored document is from a newer client: show the defaults and refuse to overwrite it. */
  readonly higherSchema: boolean;
}

export function normalizeThemeMode(value: unknown): ThemeModePref {
  return value === "light" || value === "dark" || value === "system" ? value : "system";
}

/** Snaps a scale to the nearest supported step (90, 100, 110, 125 percent). */
export function normalizeUiScale(value: unknown): number {
  if (typeof value !== "number" || !Number.isFinite(value) || value <= 0) return 1;
  let best = 1;
  let bestDiff = Math.abs(value - 1);
  for (const step of UI_SCALES) {
    const diff = Math.abs(value - step);
    if (diff < bestDiff) {
      best = step;
      bestDiff = diff;
    }
  }
  return best;
}

export function uiScaleLabel(scale: number): string {
  return `${Math.round(normalizeUiScale(scale) * 100)}%`;
}

export class PreferencesDecodeError extends Error {
  constructor() {
    super("The stored app preferences could not be read");
    this.name = "PreferencesDecodeError";
  }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

export function decodePreferences(raw: string): { readonly document: PreferencesDocument; readonly higherSchema: boolean } {
  if (raw.trim() === "") return { document: DEFAULT_PREFERENCES, higherSchema: false };
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch {
    throw new PreferencesDecodeError();
  }
  if (!isRecord(parsed)) throw new PreferencesDecodeError();
  const version = typeof parsed.schema_version === "number" ? parsed.schema_version : 0;
  if (version > PREFS_SCHEMA_VERSION) return { document: DEFAULT_PREFERENCES, higherSchema: true };
  return { document: { themeMode: normalizeThemeMode(parsed.theme_mode), uiScale: normalizeUiScale(parsed.ui_scale) }, higherSchema: false };
}

export function encodePreferences(doc: PreferencesDocument): string {
  return JSON.stringify({ schema_version: PREFS_SCHEMA_VERSION, theme_mode: normalizeThemeMode(doc.themeMode), ui_scale: normalizeUiScale(doc.uiScale) });
}

/** The mode the page shows: `system` follows the operating system, and reads light when the system's choice is unknown. */
export function resolveThemeMode(mode: ThemeModePref, systemPrefersDark: boolean | undefined): "light" | "dark" {
  if (mode === "system") return systemPrefersDark ? "dark" : "light";
  return mode;
}
