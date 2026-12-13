// Environment labels and connection colors (FUG-291, database.mdx §4). A label has no default: the user chooses one,
// and Save stays off until they do. `dev`, `uat` and `stg` are the labels that are not prod-like; every other label,
// custom ones included, is treated like prod by the host.

import type { HueName, StatusKind } from "../../../../kit";

export const ENV_PRESETS = ["dev", "uat", "stg", "prod"] as const;
export type EnvPreset = (typeof ENV_PRESETS)[number];

/** The longest label, in characters (internal/database MaxLabelRunes). */
export const ENV_LABEL_MAX = 32;

export type EnvTone = EnvPreset | "custom";

/** The label as the host stores it: trimmed and lower-cased. */
export function normalizeEnvLabel(label: string): string {
  return label.trim().toLowerCase();
}

export function envTone(label: string): EnvTone {
  const normal = normalizeEnvLabel(label);
  return (ENV_PRESETS as readonly string[]).includes(normal) ? (normal as EnvPreset) : "custom";
}

/** True for every label other than dev, uat and stg: the host asks before a write and refuses an agent write. */
export function isProdLike(label: string): boolean {
  const tone = envTone(label);
  return tone === "prod" || tone === "custom";
}

export type EnvBadgeSpec = { readonly variant: "status"; readonly status: StatusKind } | { readonly variant: "hue"; readonly hue: HueName };

/** How the label's chip looks: green dev, blue uat, amber stg, red prod, violet for a custom label. */
export function envBadge(label: string): EnvBadgeSpec {
  switch (envTone(label)) {
    case "dev":
      return { variant: "status", status: "success" };
    case "uat":
      return { variant: "status", status: "info" };
    case "stg":
      return { variant: "status", status: "warning" };
    case "prod":
      return { variant: "status", status: "danger" };
    case "custom":
      return { variant: "hue", hue: "violet" };
  }
}

/** The label error, or undefined: required, no default, and a custom label is bounded. */
export function envLabelError(label: string): string | undefined {
  const normal = normalizeEnvLabel(label);
  if (normal === "") return "Choose an environment label.";
  if (Array.from(normal).length > ENV_LABEL_MAX) return `Use at most ${ENV_LABEL_MAX} characters.`;
  if (/[\p{Cc}\p{Cf}\u2028\u2029]/u.test(normal)) return "Use letters, digits and punctuation only.";
  return undefined;
}

export interface ColorChoice {
  /** What the host stores: `#rrggbb`. */
  readonly hex: string;
  readonly name: string;
  /** The class that paints it (the palette step whose value the stored hex names): the layout contract keeps the `style` prop for virtualization. */
  readonly swatch: string;
}

/** `#rrggbb` from its three channels. The stored color is data for the host; it is never painted from this text (the swatch class does that). */
const hexOf = (r: number, g: number, b: number): string => `#${[r, g, b].map((n) => n.toString(16).padStart(2, "0")).join("")}`;

/** The color dot choices; the host accepts `#rrggbb` or none. Each class is written out whole so the stylesheet generator finds it. */
export const CONNECTION_COLORS: readonly ColorChoice[] = [
  { hex: hexOf(239, 68, 68), name: "Red", swatch: "bg-red-500" },
  { hex: hexOf(249, 115, 22), name: "Orange", swatch: "bg-orange-500" },
  { hex: hexOf(234, 179, 8), name: "Yellow", swatch: "bg-yellow-500" },
  { hex: hexOf(34, 197, 94), name: "Green", swatch: "bg-green-500" },
  { hex: hexOf(20, 184, 166), name: "Teal", swatch: "bg-teal-500" },
  { hex: hexOf(59, 130, 246), name: "Blue", swatch: "bg-blue-500" },
  { hex: hexOf(139, 92, 246), name: "Violet", swatch: "bg-violet-500" },
  { hex: hexOf(236, 72, 153), name: "Pink", swatch: "bg-pink-500" },
];

/** The stored value of a choice by name, for code that has to name one (a preview's seed data). */
export const connectionColorHex = (name: string): string => CONNECTION_COLORS.find((c) => c.name === name)?.hex ?? "";

/** The class that paints a connection's color dot, or undefined for none or a color that is not one of the choices. */
export function dotClass(color: string): string | undefined {
  return CONNECTION_COLORS.find((c) => c.hex.toLowerCase() === color.toLowerCase())?.swatch;
}
