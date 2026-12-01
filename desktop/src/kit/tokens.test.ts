import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const TOKENS_CSS = fs.readFileSync(path.join(path.dirname(fileURLToPath(import.meta.url)), "tokens.css"), "utf8");

interface RGB {
  r: number;
  g: number;
  b: number;
}

function parseHex(hex: string): RGB {
  const value = Number.parseInt(hex.slice(1), 16);
  return { r: (value >> 16) & 0xff, g: (value >> 8) & 0xff, b: value & 0xff };
}

function toLinear(v: number): number {
  const s = v / 255;
  return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
}

function contrastRatio(a: RGB, b: RGB): number {
  const lum = (c: RGB) => 0.2126 * toLinear(c.r) + 0.7152 * toLinear(c.g) + 0.0722 * toLinear(c.b);
  const la = lum(a);
  const lb = lum(b);
  return (Math.max(la, lb) + 0.05) / (Math.min(la, lb) + 0.05);
}

function blendSrgb(bg: RGB, fg: RGB, alpha: number): RGB {
  return {
    r: Math.round(bg.r + alpha * (fg.r - bg.r)),
    g: Math.round(bg.g + alpha * (fg.g - bg.g)),
    b: Math.round(bg.b + alpha * (fg.b - bg.b)),
  };
}

function extractVars(blockSelector: string): Map<string, string> {
  const escaped = blockSelector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const match = TOKENS_CSS.match(new RegExp(`${escaped}\\s*\\{([\\s\\S]*?)\\n\\}`));
  if (!match?.[1]) throw new Error(`missing block: ${blockSelector}`);
  const vars = new Map<string, string>();
  for (const line of match[1].split("\n")) {
    const kv = line.match(/^\s*(--[a-z0-9-]+):\s*([^;]+);/);
    if (kv?.[1] && kv[2]) vars.set(kv[1], kv[2].trim());
  }
  return vars;
}

const MODES = [
  { name: "light", vars: extractVars(':root,\n[data-theme="light"]') },
  { name: "dark", vars: extractVars('[data-theme="dark"],\n.dark') },
] as const;

const BG_KEYS = ["--app-bg", "--canvas-bg", "--surface-base", "--surface-raised", "--surface-tinted"] as const;
const FG_KEYS = [
  "--fg",
  "--fg-muted",
  "--fg-subtle",
  "--icon-muted",
  "--palette-red",
  "--palette-orange",
  "--palette-yellow",
  "--palette-green",
  "--palette-teal",
  "--palette-blue",
  "--palette-violet",
  "--palette-pink",
] as const;
const HUES = ["red", "orange", "yellow", "green", "teal", "blue", "violet", "pink"] as const;

describe("tokens.css contrast and derivation invariants", () => {
  it("keeps every text and palette hue >= 4.5:1 on every chrome background in light and dark modes", () => {
    for (const mode of MODES) {
      for (const bgKey of BG_KEYS) {
        const bg = parseHex(mode.vars.get(bgKey) ?? "");
        for (const fgKey of FG_KEYS) {
          const fg = parseHex(mode.vars.get(fgKey) ?? "");
          expect(contrastRatio(fg, bg), `${mode.name} ${fgKey} on ${bgKey}`).toBeGreaterThanOrEqual(4.5);
        }
      }

      const actionFg = parseHex(mode.vars.get("--action-fg") ?? "");
      for (const actionKey of ["--action", "--action-hover", "--action-pressed"] as const) {
        const actionBg = parseHex(mode.vars.get(actionKey) ?? "");
        expect(contrastRatio(actionFg, actionBg), `${mode.name} action-fg on ${actionKey}`).toBeGreaterThanOrEqual(4.5);
      }

      const fgMuted = parseHex(mode.vars.get("--fg-muted") ?? "");
      const fgSubtle = parseHex(mode.vars.get("--fg-subtle") ?? "");
      for (const bgKey of BG_KEYS) {
        const bg = parseHex(mode.vars.get(bgKey) ?? "");
        expect(contrastRatio(fgSubtle, bg), `${mode.name} subtle < muted on ${bgKey}`).toBeLessThan(contrastRatio(fgMuted, bg));
      }
    }
  });

  it("pins Onyx/Carbon/Jet Black neutral dark surfaces and keeps prefers-color-scheme in sync", () => {
    const dark = MODES[1].vars;
    expect(dark.get("--app-bg")).toBe("#020202");
    expect(dark.get("--canvas-bg")).toBe("#111111");
    expect(dark.get("--surface-tinted")).toBe("#141414");
    expect(dark.get("--surface-base")).toBe("#171717");
    expect(dark.get("--surface-raised")).toBe("#1d1d1d");
    expect(dark.get("--border")).toBe("#2e2e2e");
    expect(dark.get("--action-fg")).toBe("#111111");

    const mediaDark = extractVars(':root:not([data-theme="light"])');
    for (const key of [
      "--app-bg",
      "--canvas-bg",
      "--surface-tinted",
      "--surface-base",
      "--surface-raised",
      "--border",
      "--action-fg",
      "--fg-muted",
      "--fg-subtle",
    ] as const) {
      expect(mediaDark.get(key), `media dark ${key}`).toBe(dark.get(key));
    }
  });

  it("keeps every soft hue tone foreground >= 4.5:1 over its 14% blended fill on every chrome background", () => {
    for (const mode of MODES) {
      for (const hue of HUES) {
        const hueColor = parseHex(mode.vars.get(`--palette-${hue}`) ?? "");
        const toneFg = parseHex(mode.vars.get(`--tone-${hue}-fg`) ?? "");
        for (const bgKey of BG_KEYS) {
          const bg = parseHex(mode.vars.get(bgKey) ?? "");
          const blended = blendSrgb(bg, hueColor, 0.14);
          expect(contrastRatio(toneFg, blended), `${mode.name} tone-${hue}-fg on ${bgKey}`).toBeGreaterThanOrEqual(4.5);
        }
      }

      const danger = parseHex(mode.vars.get("--palette-red") ?? "");
      const dangerFg = parseHex(mode.vars.get("--danger-fg") ?? "");
      for (const bgKey of BG_KEYS) {
        const bg = parseHex(mode.vars.get(bgKey) ?? "");
        for (const alpha of [0.14, 0.22, 0.3]) {
          expect(contrastRatio(dangerFg, blendSrgb(bg, danger, alpha)), `${mode.name} danger-fg at ${alpha} on ${bgKey}`).toBeGreaterThanOrEqual(4.5);
        }
      }
    }
  });
});
