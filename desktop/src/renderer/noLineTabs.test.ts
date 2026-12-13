import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

// FUG-312: the app follows the islands look, so no tab list uses the underline (`line`) variant; every tab is the default shadcn style.
const RENDERER_DIR = path.dirname(fileURLToPath(import.meta.url));

function walk(dir: string): string[] {
  return fs.readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) return walk(full);
    return entry.isFile() && full.endsWith(".tsx") && !full.endsWith(".test.tsx") ? [full] : [];
  });
}

const LINE_VARIANT = /variant=(?:"line"|'line'|\{\s*["'`]line["'`]\s*\})/;

describe("tab variants", () => {
  it('has no variant="line" on a tabs list under src/renderer', () => {
    const files = walk(RENDERER_DIR);
    expect(files.length).toBeGreaterThan(0);
    const violations = files.filter((file) => LINE_VARIANT.test(fs.readFileSync(file, "utf8"))).map((file) => path.relative(RENDERER_DIR, file));
    expect(violations).toEqual([]);
  });

  it("recognises the forms it forbids", () => {
    for (const source of ['<ShadcnTabsList variant="line">', "<ShadcnTabsList variant={'line'}>", '<ShadcnTabsList variant={ "line" }>']) {
      expect(LINE_VARIANT.test(source)).toBe(true);
    }
    expect(LINE_VARIANT.test('<ShadcnTabsList variant="default">')).toBe(false);
  });
});
