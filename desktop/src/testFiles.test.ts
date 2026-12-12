import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import config from "../vitest.config.mts";

const DESKTOP_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const SRC_DIR = path.join(DESKTOP_DIR, "src");

// Any extension a test runner would treat as a test file. `*.spec.*` belongs to Playwright and lives under
// `e2e/`; one under `src/` would be run by nothing, so it is reported too.
const TEST_FILE = /\.(test|spec)\.[cm]?[jt]sx?$/;

function walk(dir: string): string[] {
  const out: string[] = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name !== "node_modules") out.push(...walk(full));
    } else if (entry.isFile() && TEST_FILE.test(entry.name)) {
      out.push(path.relative(DESKTOP_DIR, full).split(path.sep).join("/"));
    }
  }
  return out;
}

describe("vitest include pattern", () => {
  it("covers every test file under src", () => {
    const include = config.test?.include ?? [];
    expect(include.length).toBeGreaterThan(0);
    const files = walk(SRC_DIR);
    expect(files.length).toBeGreaterThan(0);
    const unrun = files.filter((file) => !include.some((glob) => path.posix.matchesGlob(file, glob)));
    // A file listed here is silently never run: widen `test.include` in vitest.config.mts or move the file.
    expect(unrun).toEqual([]);
  });

  it("matches .ts and .tsx test files and nothing else", () => {
    const include = config.test?.include ?? [];
    const matches = (file: string) => include.some((glob) => path.posix.matchesGlob(file, glob));
    expect(matches("src/a/b.test.ts")).toBe(true);
    expect(matches("src/a/b.test.tsx")).toBe(true);
    expect(matches("src/a/b.test.mts")).toBe(false);
    expect(matches("src/a/b.spec.ts")).toBe(false);
  });
});
