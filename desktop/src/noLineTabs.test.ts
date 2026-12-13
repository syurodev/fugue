import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

// FUG-312: the app follows the islands look, so no tab list uses the underline (`line`) variant; every tab is the default shadcn style.
// Only the registry primitive may name it, since it defines the variant.
const SRC_DIR = path.dirname(fileURLToPath(import.meta.url));
const PRIMITIVE = path.join(SRC_DIR, "kit", "shadcn-tabs.tsx");
const SELF = fileURLToPath(import.meta.url);

function walk(dir: string): string[] {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) return entry.name === "gen" || entry.name === "fonts" || entry.name === "node_modules" ? [] : walk(full);
    return entry.isFile() && /\.(ts|tsx)$/.test(entry.name) && full !== PRIMITIVE && full !== SELF ? [full] : [];
  });
}

// `variant="line"`, `variant={"line"}`, `variant={cond ? "line" : "default"}`, `variant: "line"`: the word `variant` and a `line` literal a few characters apart.
const LINE_VARIANT = /\bvariant\s*[=:]\s*\{?[^}>;\n]{0,60}?["'`]line["'`]/;

describe("tab variants", () => {
  it('has no variant "line" anywhere under src outside the registry primitive', () => {
    const files = walk(SRC_DIR);
    expect(files.length).toBeGreaterThan(0);
    const violations = files.filter((file) => LINE_VARIANT.test(fs.readFileSync(file, "utf8"))).map((file) => path.relative(SRC_DIR, file));
    expect(violations).toEqual([]);
  });

  it("recognises the forms it forbids and lets the default pass", () => {
    const bad = [
      '<ShadcnTabsList variant="line">',
      "<ShadcnTabsList variant={'line'}>",
      '<ShadcnTabsList variant={ "line" }>',
      '<ShadcnTabsList variant={compact ? "line" : "default"}>',
      '<ShadcnTabsList variant={compact ? "default" : "line"}>',
    ];
    for (const source of bad) expect(LINE_VARIANT.test(source), source).toBe(true);
    for (const source of ['<ShadcnTabsList variant="default">', '<Tabs aria-label="line">', 'const n = lines === 1 ? "line" : "lines";']) {
      expect(LINE_VARIANT.test(source), source).toBe(false);
    }
  });
});
